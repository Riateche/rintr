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

mod borrow_check;
mod builder;
mod builtins;
mod cache;
mod context;
mod definitions;
mod error;
mod execution;
mod global_caches;
mod import;
mod infer;
mod init_scopes;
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
        borrow_check::Cfg,
        context::{InterpreterInner, StdoutSink},
        error::unsupported,
        execution::{StackConfig, call_main_function},
        namespace::ValueNamespaceItemKind,
        package::Package,
        packages::Definitions,
        type_::Type,
    },
    proc_macro2::Span,
    std::{
        io::Write,
        path::Path,
        sync::{Arc, mpsc},
    },
    syn::Ident,
};

/// A handle to an interpreter.
///
/// Cheap to clone: every clone shares the same loaded packages and memoized results. All
/// methods take `&self`, and any number of threads can load packages and execute entry
/// points at the same time.
#[derive(Clone)]
pub struct Interpreter(Arc<InterpreterInner>);

const fn assert_send_sync<T: Send + Sync>() {}
const _: () = assert_send_sync::<Interpreter>();

/// Parameters of an execution request.
#[derive(Debug, Clone)]
pub struct ExecutionOptions {
    /// Send the program's output to the specified sender if present.
    /// Otherwise, write it to the process's stdout.
    pub stdout_sender: Option<mpsc::SyncSender<Vec<u8>>>,
    /// Bytes of stack interpreted code runs on. See [`DEFAULT_STACK_SIZE`].
    pub stack_size: usize,
    /// How deep interpreted calls may nest. See [`DEFAULT_MAX_CALL_DEPTH`].
    pub max_call_depth: usize,
}

impl Default for ExecutionOptions {
    fn default() -> Self {
        Self {
            stdout_sender: None,
            stack_size: DEFAULT_STACK_SIZE,
            max_call_depth: DEFAULT_MAX_CALL_DEPTH,
        }
    }
}

impl ExecutionOptions {
    fn stdout(&self) -> StdoutSink {
        StdoutSink {
            capture: self.stdout_sender.is_some(),
            sender: self.stdout_sender.clone(),
        }
    }

    fn stack_config(&self) -> StackConfig {
        StackConfig {
            size: self.stack_size,
            max_call_depth: self.max_call_depth,
        }
    }
}

impl Interpreter {
    pub fn builder() -> InterpreterBuilder {
        InterpreterBuilder::new()
    }

    pub fn new() -> Self {
        Self::builder().build().expect("initialization failed")
    }

    pub fn has_package(&self, id: &PackageId) -> bool {
        self.0.has_package(id)
    }

    /// Remove a package that no other package depends on.
    ///
    /// Clears global caches.
    pub fn remove_package(&self, id: &PackageId) -> Result<()> {
        self.0.remove_package(id)
    }

    pub fn load_package(
        &self,
        config: PackageConfig,
        file_name: &str,
        content: &str,
        use_cache: bool,
    ) -> Result<()> {
        self.0.load_crate(config, file_name, content, use_cache)
    }

    pub fn package_as_dependency_config(
        &self,
        package_id: &PackageId,
    ) -> Result<PackageDependencyConfig> {
        self.0.package_as_dependency_config(package_id)
    }

    /// Load more code into the specified `scope` of an existing package.
    ///
    /// Fails while anything else uses that package, such as a running execution.
    /// Clears global caches.
    pub fn load_source_file(&self, scope: &ScopePath, file_path: impl AsRef<Path>) -> Result<()> {
        let name = file_path.as_ref().display().to_string();
        let content = fs_err::read_to_string(file_path.as_ref())
            .context(ErrorLevel::Detailed, "failed to read source file")?;
        self.0.load_str_from_source(scope, &name, &content)
    }

    /// See [`Self::load_source_file`].
    pub fn load_source(&self, scope: &ScopePath, name: Option<&str>, content: &str) -> Result<()> {
        let name = name.unwrap_or("<unnamed>");
        self.0.load_str_from_source(scope, name, content)
    }

    pub fn add_empty_crate(&self, package_id: PackageId) -> Result<()> {
        self.0.add_package(Arc::new(Package::new(
            PackageConfig {
                package_id: package_id.clone(),
                crate_name: Ident::new(package_id.display(), Span::call_site()),
                overflow_checks: self.0.overflow_checks(),
                test: false,
                borrow_check: true,
                dependencies: Default::default(),
            },
            None,
        )?))
    }

    /// Fails while anything else uses the dependant package, such as a running execution.
    /// Clears global caches.
    pub fn add_dependency(
        &self,
        dependant: &PackageId,
        dependency: &PackageId,
        dependency_crate_name: &str,
    ) -> Result<()> {
        self.0
            .add_dependency(dependant, dependency, dependency_crate_name)
    }

    /// Lower a function of `package_id`'s root module and render it as Rust-like source.
    ///
    /// For inspecting and snapshot-testing the lowering. Not part of the interpreter's job.
    pub fn lowered_body(&self, package_id: &PackageId, name: &str) -> Result<String> {
        self.with_lowered_body(package_id, name, |body, definitions| {
            let mut output = String::new();
            display_with_promoted(body, definitions, "", &mut output)?;
            Ok(output)
        })
    }

    /// Lower a function of `package_id`'s root module and render the control-flow graph the
    /// borrow checker builds from it, one node per line.
    ///
    /// For inspecting and snapshot-testing the graph. Not part of the interpreter's job.
    pub fn control_flow_graph(&self, package_id: &PackageId, name: &str) -> Result<String> {
        self.with_lowered_body(package_id, name, |body, _| {
            Ok(Cfg::build(body)?.display().to_string())
        })
    }

    fn with_lowered_body<T>(
        &self,
        package_id: &PackageId,
        name: &str,
        f: impl FnOnce(&execution::Body, Definitions<'_>) -> Result<T>,
    ) -> Result<T> {
        let view = self.0.view(package_id)?;
        let definitions = self.0.definitions(&view, StackConfig::default());
        let scope_path = package_id.root_scope_path();
        let item = view
            .scope(&scope_path)?
            .value_namespace
            .get(&Ident::new(name, Span::call_site()))
            .context(ErrorLevel::Detailed, "no such function")?;
        let ValueNamespaceItemKind::Function(item) = &item.kind else {
            bail!(ErrorLevel::Detailed, "`{name}` is not a function");
        };
        let definition = item.definition(definitions, ErrorLevel::Detailed)?;
        let body = definition.lowered_body(definitions, ErrorLevel::Detailed)?;
        f(&body, definitions)
    }

    /// Run `package_id`'s `main`, or its tests if it was loaded as a test package.
    pub fn execute_entry_point(
        &self,
        package_id: &PackageId,
        options: &ExecutionOptions,
    ) -> Result<()> {
        let view = self.0.view(package_id)?;
        let definitions = self.0.definitions(&view, options.stack_config());
        let stdout = options.stdout();
        if view.package(package_id)?.config().test {
            run_tests(definitions, &stdout, package_id)
        } else {
            run_main(definitions, &stdout, package_id)
        }
    }
}

fn run_main(
    definitions: Definitions<'_>,
    stdout: &StdoutSink,
    package_id: &PackageId,
) -> Result<()> {
    let scope_path = package_id.root_scope_path();
    let scope = definitions.item_graph.scope(&scope_path)?;
    let main = scope
        .value_namespace
        .get(&Ident::new("main", Span::call_site()))
        .context(ErrorLevel::Detailed, "no main function")?;
    let main_function = match &main.kind {
        ValueNamespaceItemKind::Function(item) => {
            item.definition(definitions, ErrorLevel::Detailed)?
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
    call_main_function(definitions, stdout, &main_function)?;
    Ok(())
}

fn run_tests(
    definitions: Definitions<'_>,
    stdout: &StdoutSink,
    package_id: &PackageId,
) -> Result<()> {
    let scope_path = package_id.root_scope_path();
    let scope = definitions.item_graph.scope(&scope_path)?;

    // TODO: find in all namespaces
    let test_fns = scope
        .value_namespace
        .all()
        .filter_map(|v| v.kind.as_function())
        .map(|v| v.definition(definitions, ErrorLevel::Detailed))
        .filter(|v| v.as_ref().is_ok_and(|v| v.is_test()))
        .collect::<Result<Vec<_>>>()?;

    let count = test_fns.len();
    stdout.print(format!(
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
        stdout.print(format!("test {name} ... "))?;
        std::io::stdout()
            .flush()
            .context(ErrorLevel::Detailed, "failed to flush stdout")?;

        match call_main_function(definitions, stdout, test_fn) {
            Ok(_return_value) => {
                stdout.print("ok\n")?;
                passed += 1;
            }
            Err(e) => {
                stdout.print("FAILED\n")?;
                failures.push((name, e));
            }
        }
    }

    let failed = failures.len();
    stdout.print("\n")?;

    if !failures.is_empty() {
        stdout.print("failures:\n\n")?;
        for (name, err) in &failures {
            stdout.print(format!("---- {name} ----\n"))?;
            stdout.print(format!("{err:?}\n\n"))?;
        }
        stdout.print("failures:")?;
        for (name, _) in &failures {
            stdout.print(format!("    {name}\n"))?;
        }
        stdout.print("\n")?;
    }

    let result = if failed == 0 { "ok" } else { "FAILED" };
    stdout.print(format!(
        "test result: {result}. {passed} passed; {failed} failed;\n"
    ))?;

    if failed > 0 {
        bail!(ErrorLevel::Detailed, "{failed} test(s) failed");
    }

    Ok(())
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

/// Render `body`, followed by the body of every const lowering made up for it -- a promoted
/// constant, or a temporary a const or static extends -- under the name `body` is shown
/// to call it by. `prefix` is what leads to `body` itself, if it is such a const.
fn display_with_promoted(
    body: &execution::Body,
    definitions: Definitions<'_>,
    prefix: &str,
    output: &mut String,
) -> Result<()> {
    let display = body.display();
    output.push_str(&display.to_string());
    for (index, definition) in display.promoted().iter().enumerate() {
        let name = format!("{prefix}promoted{index}");
        output.push_str(&format!("\n\n{name}:\n"));
        let body = definition.lowered_body(definitions, ErrorLevel::Detailed)?;
        display_with_promoted(&body, definitions, &format!("{name}."), output)?;
    }
    Ok(())
}
