//! Main stages of loading and running the code:
//!
//! 1. **Tokenization**: using `proc-macro2-send`.
//! 2. **Syntax tree parsing**: using `syn-send`.
//! 3. **Scope initialization**: we determine `ScopePath` and create a `Scope` for every
//!    syntactic structure that has significance in name resolution: module, type, trait,
//!    impl block, function, closure, block, etc. During that phase, we also
//!    create namespace items for all encountered declarations (except imports).
//! 4. **Import resolution**: we process `use` statements and insert new namespace items
//!    created by them. (Note: for glob imports, we only resolve the base path, but we don't insert
//!    namespace items.)
//! 5. **Impl registration**: now that we can parse type and trait references in the code,
//!    we enumerate items in `impl` blocks and place them in namespaces
//!    or in the method registry or trait impl registry, depending on the item types.
//! 6. **Analysis**: the body of every function and const that gets executed is turned
//!    into a fully typed representation: paths are resolved, method
//!    and operator calls are bound to concrete functions, and every expression has a
//!    known type.
//! 7. **Lowering**: the analyzed body is turned into the executable representation
//!    (`execution::Body`): sub-expressions are lifted into locals, every value gets a
//!    place to live, value-bearing `break`/`return` become an assignment plus a jump, and
//!    drops become explicit statements. The result cannot represent an unresolved type or
//!    an unpromoted operator.
//! 8. **Execution**: the lowered bodies are evaluated. Nothing is
//!    resolved or inferred at this point.

#![recursion_limit = "256"]

mod builder;
mod builtins;
mod cache;
mod context;
mod definitions;
mod error;
mod execution;
mod import;
mod init_scopes;
mod instantiations;
mod layout;
mod macros;
mod namespace;
mod operators;
mod package;
mod package_config;
mod package_id;
mod packages;
mod parser;
mod path_resolver;
mod register_impls;
mod scope;
mod scope_path;
mod scope_walker;
mod scoped;
#[doc(hidden)]
pub mod tracing;
mod type_;
mod type_check;
mod vtable;
mod well_known;

#[doc(hidden)]
/// `IndexMap` with a fast, non-DoS-resistant hasher.
///
/// The scope tree and the namespaces are probed on every name lookup, and none of their keys
/// come from untrusted input, so SipHash buys nothing here. Insertion order -- and therefore
/// every snapshot -- is unaffected: `IndexMap` keeps that independently of the hasher.
pub(crate) type FastIndexMap<K, V> = indexmap::IndexMap<K, V, foldhash::fast::RandomState>;

pub use crate::error::with_thread_local_config;

pub use crate::{
    builder::InterpreterBuilder,
    error::{Context, Error, ErrorId, ErrorLevel, Result, ThreadLocalConfig, WithErrSpan},
    execution::{DEFAULT_MAX_CALL_DEPTH, DEFAULT_STACK_SIZE},
    package_config::{PackageConfig, PackageDependencyConfig},
    package_id::{
        ALLOC_PACKAGE_ID, CORE_PACKAGE_ID, DEFAULT_PACKAGE_ID, PackageId, STD_PACKAGE_ID,
    },
    scope_path::ScopePath,
};

use {
    crate::{
        builtins::override_builtins, error::unsupported, execution::call_main_function,
        namespace::ValueNamespaceItemKind, package::Package, type_::Type,
    },
    proc_macro2::Span,
    std::sync::mpsc,
    syn::Ident,
};

use {
    crate::context::InterpreterContext,
    std::{
        io::{Write, stdout},
        path::Path,
    },
};

pub struct Interpreter {
    context: InterpreterContext,
}

impl Interpreter {
    pub fn builder() -> InterpreterBuilder {
        InterpreterBuilder::new()
    }

    pub fn new() -> Self {
        Self::builder().build().expect("initialization failed")
    }

    pub fn set_capture_stdout(&mut self, value: bool) {
        self.context.stdout.capture = value;
    }

    pub fn set_stdout_sender(&mut self, sender: Option<mpsc::SyncSender<Vec<u8>>>) {
        self.context.stdout.sender = sender;
    }

    pub fn has_package(&self, id: &PackageId) -> bool {
        self.context.scopes.has_package(id)
    }

    pub fn remove_package(&mut self, id: &PackageId) -> Result<()> {
        self.context.remove_package(id)
    }

    pub fn load_package(
        &mut self,
        config: PackageConfig,
        file_name: &str,
        content: &str,
        use_cache: bool,
    ) -> Result<()> {
        self.context
            .load_crate(config, file_name, content, use_cache)
    }

    pub fn package_as_dependency_config(
        &self,
        package_id: &PackageId,
    ) -> Result<PackageDependencyConfig> {
        self.context.scopes.package_as_dependency_config(package_id)
    }

    pub fn load_source_file(
        &mut self,
        scope: &ScopePath,
        file_path: impl AsRef<Path>,
    ) -> Result<()> {
        let name = file_path.as_ref().display().to_string();
        let content = fs_err::read_to_string(file_path.as_ref())
            .context(ErrorLevel::Detailed, "failed to read source file")?;
        self.context.load_str_from_source(scope, &name, &content)
    }

    pub fn load_source(
        &mut self,
        scope: &ScopePath,
        name: Option<&str>,
        content: &str,
    ) -> Result<()> {
        let name = name.unwrap_or("<unnamed>");
        self.context.load_str_from_source(scope, name, content)
    }

    pub fn add_empty_crate(&mut self, package_id: PackageId) -> Result<()> {
        self.context.add_package(Package::new(
            PackageConfig {
                package_id: package_id.clone(),
                crate_name: Ident::new(package_id.display(), Span::call_site()),
                overflow_checks: self.context.overflow_checks,
                test: false,
                dependencies: Default::default(),
            },
            None,
        )?)
    }

    pub fn add_dependency(
        &mut self,
        dependant: &PackageId,
        dependency: &PackageId,
        dependency_crate_name: &str,
    ) -> Result<()> {
        self.context
            .add_dependency(dependant, dependency, dependency_crate_name)
    }

    /// Lower a function of the default package and render it as Rust-like source.
    ///
    /// For inspecting and snapshot-testing the lowering. Not part of the interpreter's job.
    pub fn lowered_body(&self, name: &str) -> Result<String> {
        let scope_path = DEFAULT_PACKAGE_ID.root_scope_path();
        let item = self
            .context
            .scopes
            .scope(&scope_path)?
            .value_namespace
            .get(&Ident::new(name, Span::call_site()))
            .context(ErrorLevel::Detailed, "no such function")?;
        let ValueNamespaceItemKind::Function(item) = &item.kind else {
            bail!(ErrorLevel::Detailed, "`{name}` is not a function");
        };
        let definition = item.definition(self.context.definitions(), ErrorLevel::Detailed)?;
        let body = definition.lowered_body(self.context.definitions(), ErrorLevel::Detailed)?;
        Ok(body.display().to_string())
    }

    pub fn execute_entry_point(&mut self) -> Result<()> {
        if self
            .context
            .scopes
            .package(&DEFAULT_PACKAGE_ID)?
            .config()
            .test
        {
            self.run_tests()
        } else {
            self.run_main()
        }
    }

    fn run_main(&mut self) -> Result<()> {
        let scope_path = DEFAULT_PACKAGE_ID.root_scope_path();
        let scope = self.context.scopes.scope(&scope_path)?;
        let main = scope
            .value_namespace
            .get(&Ident::new("main", Span::call_site()))
            .context(ErrorLevel::Detailed, "no main function")?;
        let main_function = match &main.kind {
            ValueNamespaceItemKind::Function(item) => {
                item.definition(self.context.definitions(), ErrorLevel::Detailed)?
            }
            _ => {
                bail!(Error::new(
                    ErrorId::InvalidMain,
                    main.kind.ident(),
                    format!(
                        "expected `main` function, provided {}",
                        main.kind.description_for_error()
                    ),
                    "not a function",
                    ErrorLevel::Detailed,
                ));
            }
        };
        if !main_function.fn_type().arguments().is_empty() {
            bail!(Error::new(
                ErrorId::InvalidMain,
                &main_function.implementation().arguments_span(),
                "`main` function cannot have arguments",
                "not allowed",
                ErrorLevel::Detailed,
            ));
        }
        // Nothing calls `main`, so there is no caller for `Location::caller()` to report and
        // the attribute would only ever report `main`'s own declaration. `rustc` rejects it
        // for the same reason.
        if main_function.is_track_caller() {
            bail!(Error::new(
                ErrorId::InvalidMain,
                main_function.ident(),
                "`main` function is not allowed to be `#[track_caller]`",
                "not allowed",
                ErrorLevel::Detailed,
            ));
        }
        if main_function.fn_type().return_type() != &Type::UNIT {
            let span = main_function.implementation().return_type_span();
            // TODO: allow and handle types that implement `std::process::Termination`.
            bail!(unsupported(
                &span,
                "non-unit return type",
                ErrorLevel::Detailed
            ));
        }
        call_main_function(&self.context, &main_function)?;
        Ok(())
    }

    fn run_tests(&mut self) -> Result<()> {
        let scope_path = DEFAULT_PACKAGE_ID.root_scope_path();
        let scope = self.context.scopes.scope(&scope_path)?;

        // TODO: find in all namespaces
        let test_fns = scope
            .value_namespace
            .all()
            .filter_map(|v| v.kind.as_function())
            .map(|v| v.definition(self.context.definitions(), ErrorLevel::Detailed))
            .filter(|v| v.as_ref().is_ok_and(|v| v.is_test()))
            .collect::<Result<Vec<_>>>()?;

        let count = test_fns.len();
        self.context.print_to_stdout(format!(
            "running {count} test{}\n",
            if count == 1 { "" } else { "s" }
        ))?;

        let mut passed = 0usize;
        let mut failures: Vec<(String, Error)> = Vec::new();

        for test_fn in &test_fns {
            if !test_fn.fn_type().arguments().is_empty() {
                bail!(Error::new(
                    ErrorId::InvalidMain,
                    &test_fn.implementation().arguments_span(),
                    "test function cannot have arguments",
                    "not allowed",
                    ErrorLevel::Detailed,
                ));
            }
            if test_fn.fn_type().return_type() != &Type::UNIT {
                let span = test_fn.ident();
                // TODO: allow and handle types that implement `std::process::Termination`.
                bail!(unsupported(
                    &span,
                    "non-unit return type",
                    ErrorLevel::Detailed
                ));
            }
            let name = test_fn.ident().to_string();
            self.context.print_to_stdout(format!("test {name} ... "))?;
            stdout()
                .flush()
                .context(ErrorLevel::Detailed, "failed to flush stdout")?;

            match call_main_function(&self.context, test_fn) {
                Ok(_return_value) => {
                    self.context.print_to_stdout("ok\n")?;
                    passed += 1;
                }
                Err(e) => {
                    self.context.print_to_stdout("FAILED\n")?;
                    failures.push((name, e));
                }
            }
        }

        let failed = failures.len();
        self.context.print_to_stdout("\n")?;

        if !failures.is_empty() {
            self.context.print_to_stdout("failures:\n\n")?;
            for (name, err) in &failures {
                self.context
                    .print_to_stdout(format!("---- {name} ----\n"))?;
                self.context.print_to_stdout(format!("{err:?}\n\n"))?;
            }
            self.context.print_to_stdout("failures:")?;
            for (name, _) in &failures {
                self.context.print_to_stdout(format!("    {name}\n"))?;
            }
            self.context.print_to_stdout("\n")?;
        }

        let result = if failed == 0 { "ok" } else { "FAILED" };
        self.context.print_to_stdout(format!(
            "test result: {result}. {passed} passed; {failed} failed;\n"
        ))?;

        if failed > 0 {
            bail!(ErrorLevel::Detailed, "{failed} test(s) failed");
        }

        Ok(())
    }

    pub fn remove_crate(&mut self, package_id: &PackageId) -> Result<()> {
        self.context.remove_package(package_id)
    }

    pub fn set_overflow_checks_enabled(&mut self, value: bool) {
        if self.context.overflow_checks != value {
            self.context.overflow_checks = value;
            self.reapply_builtin_overrides();
        }
    }

    /// Run `core`'s UB precondition checks, as a debug build of the same code would.
    ///
    /// Defaults to rintr's own `cfg!(debug_assertions)`. Turning them off is worth a lot of
    /// speed -- they are a large share of the calls any `core` function makes -- at the cost
    /// of the diagnostics they would have produced.
    pub fn set_ub_checks_enabled(&mut self, value: bool) {
        if self.context.ub_checks != value {
            self.context.ub_checks = value;
            self.reapply_builtin_overrides();
        }
    }

    fn reapply_builtin_overrides(&mut self) {
        let (overflow_checks, ub_checks) = (self.context.overflow_checks, self.context.ub_checks);
        override_builtins(&mut self.context, overflow_checks, ub_checks)
            .expect("failed to override builtins");
        // The override patches `builtin` on already-memoized definitions.
        self.context.instantiations.clear();
    }

    /// Run interpreted code with a stack of `value` bytes instead of [`DEFAULT_STACK_SIZE`].
    ///
    /// This doesn't apply to a program that's already running in the interpreter.
    pub fn set_stack_size(&mut self, value: usize) {
        self.context.stack_config.size = value;
    }

    /// Limit how deep interpreted calls may nest. See [`DEFAULT_MAX_CALL_DEPTH`].
    ///
    /// This doesn't apply to a program that's already running in the interpreter.
    pub fn set_max_call_depth(&mut self, value: usize) {
        self.context.stack_config.max_call_depth = value;
    }
}

impl Default for Interpreter {
    fn default() -> Self {
        Self::new()
    }
}

/// The span running from `from` to `to`.
///
/// Falls back to `from` when the two cannot be joined, which is what `syn` itself does when
/// the ends come from different sources.
fn join_spans(from: &Span, to: &Span) -> Span {
    from.join(to).unwrap_or_else(|| from.clone())
}
