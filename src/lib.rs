mod binding;
mod builtins;
mod context;
mod definitions;
mod error;
mod executor;
mod method;
mod name_resolver;
mod operators;
mod package;
mod perwlock;
mod scope;
mod source;
mod span;
#[doc(hidden)]
pub mod tracing;
mod trait_;
mod trait_impl;
mod type_;
mod value;

#[doc(hidden)]
pub use crate::error::suppress_color;

pub use crate::{
    error::{Error, ErrorBuilder, ErrorId},
    scope::{
        ALLOC_PACKAGE_ID, CORE_PACKAGE_ID, DEFAULT_PACKAGE_ID, PackageId, STD_PACKAGE_ID, ScopePath,
    },
};

use {
    crate::{
        definitions::FunctionImplementation,
        error::unsupported,
        executor::call_function,
        scope::{ValueNamespaceItem, resolve_imports},
        type_::Type,
    },
    itertools::Itertools,
    proc_macro2::Span,
    syn::{Ident, spanned::Spanned},
};

use {
    crate::{
        context::InterpreterContext,
        executor::execute_module,
        source::{Source, SourceKind},
        span::parse_tokens,
    },
    anyhow::Context,
    std::{
        io::{Write, stdout},
        path::Path,
    },
};

struct InterpreterConfig {
    capture_stdout: bool,
    run_tests: bool,
    overflow_checks: bool,
}

impl Default for InterpreterConfig {
    fn default() -> Self {
        Self {
            capture_stdout: false,
            run_tests: false,
            overflow_checks: true,
        }
    }
}

pub struct InterpreterBuilder {
    config: InterpreterConfig,
}

impl InterpreterBuilder {
    pub fn capture_stdout(mut self, value: bool) -> Self {
        self.config.capture_stdout = value;
        self
    }
    pub fn run_tests(mut self, value: bool) -> Self {
        self.config.run_tests = value;
        self
    }
    pub fn overflow_checks(mut self, value: bool) -> Self {
        self.config.overflow_checks = value;
        self
    }
    pub fn build(self) -> Interpreter {
        Interpreter {
            context: InterpreterContext::new(self.config),
        }
    }
}

pub struct Interpreter {
    context: InterpreterContext,
}

impl Interpreter {
    pub fn builder() -> InterpreterBuilder {
        InterpreterBuilder {
            config: Default::default(),
        }
    }

    pub fn new() -> Self {
        Self::builder().build()
    }

    pub fn stdout(&self) -> &[u8] {
        &self.context.stdout
    }

    pub fn default_scope_path(&self) -> &ScopePath {
        &self.context.default_scope_path
    }

    pub fn load_source_file(
        &mut self,
        scope: &ScopePath,
        file_path: impl AsRef<Path>,
    ) -> anyhow::Result<()> {
        let file_path = file_path.as_ref().to_owned();
        let content = fs_err::read_to_string(&file_path)?;
        let source = self
            .context
            .source_storage
            .add(SourceKind::File(file_path.clone()), content)?;
        self.execute_str_from_source(scope, &source)
    }

    pub fn load_source(
        &mut self,
        scope: &ScopePath,
        name: Option<String>,
        content: &str,
    ) -> anyhow::Result<()> {
        let kind = if let Some(name) = name {
            SourceKind::NamedFragment(name)
        } else {
            SourceKind::UnnamedFragment
        };
        let source = self.context.source_storage.add(kind, content.into())?;
        self.execute_str_from_source(scope, &source)
    }

    pub fn add_crate(&mut self, package_id: PackageId) -> anyhow::Result<()> {
        self.context.scopes.add_crate(package_id)
    }

    pub fn add_dependency(
        &mut self,
        dependant: &PackageId,
        dependency: &PackageId,
        dependency_crate_name: &str,
    ) -> anyhow::Result<()> {
        self.context
            .scopes
            .add_dependency(dependant, dependency, dependency_crate_name)
    }

    fn execute_str_from_source(
        &mut self,
        scope_path: &ScopePath,
        source: &Source,
    ) -> anyhow::Result<()> {
        let tokens = parse_tokens(source)?;
        let ast: syn::File =
            syn::parse2(tokens).map_err(|e| anyhow::anyhow!("parse error: {e}"))?;

        execute_module(&mut self.context, scope_path, &ast.items)?;
        resolve_imports(&mut self.context, &DEFAULT_PACKAGE_ID)?;
        Ok(())
    }

    pub fn execute_entry_point(&mut self) -> anyhow::Result<()> {
        if self.context.run_tests {
            self.run_tests()
        } else {
            self.run_main()
        }
    }

    fn run_main(&mut self) -> anyhow::Result<()> {
        let scope_path = self.context.default_scope_path.clone();
        let scope = self.context.scopes.get(&scope_path)?;
        let main = scope
            .value_namespace
            .get(&Ident::new("main", Span::call_site()))
            .context("no main function")?;
        let function = match main {
            ValueNamespaceItem::Function(definition) => definition.clone(),
            ValueNamespaceItem::UnitStruct(definition) => {
                return Err(Error::single(
                    ErrorId::InvalidMain,
                    &definition.ident(),
                    "expected `main` function, provided struct".into(),
                    "not a function".into(),
                )
                .into());
            }
            ValueNamespaceItem::UnitVariant(definition) => {
                return Err(Error::single(
                    ErrorId::InvalidMain,
                    &definition.ident(),
                    "expected `main` function, provided enum variant".into(),
                    "not a function".into(),
                )
                .into());
            }
        };
        if !function.fn_type.arguments().is_empty() {
            return Err(Error::single(
                ErrorId::InvalidMain,
                &match &function.implementation {
                    FunctionImplementation::Normal(item_fn) => item_fn.sig.inputs.span(),
                    FunctionImplementation::Constructor(_) => function.ident.span(),
                },
                "`main` function cannot have arguments".into(),
                "not allowed".into(),
            )
            .into());
        }
        if function.fn_type.return_type() != &Type::Unit {
            let span = match &function.implementation {
                FunctionImplementation::Normal(item_fn) => match &item_fn.sig.output {
                    syn::ReturnType::Default => function.ident.span(),
                    syn::ReturnType::Type(_, type_) => type_.span(),
                },
                FunctionImplementation::Constructor(_) => function.ident.span(),
            };
            // TODO: allow and handle types that implement `std::process::Termination`.
            return Err(unsupported(&span, "non-unit return type").into());
        }
        call_function(&mut self.context, &function, Vec::new())?;
        Ok(())
    }

    fn run_tests(&mut self) -> anyhow::Result<()> {
        let scope_path = self.context.default_scope_path.clone();
        let scope = self.context.scopes.get(&scope_path)?;

        let test_fns = scope
            .value_namespace
            .all()
            .filter_map(|v| v.as_function())
            .filter(|v| v.is_test)
            .cloned()
            .collect_vec();

        let count = test_fns.len();
        self.context.print_to_stdout(format!(
            "running {count} test{}\n",
            if count == 1 { "" } else { "s" }
        ))?;

        let mut passed = 0usize;
        let mut failures: Vec<(String, anyhow::Error)> = Vec::new();

        for test_fn in &test_fns {
            if !test_fn.fn_type.arguments().is_empty() {
                return Err(Error::single(
                    ErrorId::InvalidMain,
                    &match &test_fn.implementation {
                        FunctionImplementation::Normal(item_fn) => item_fn.sig.inputs.span(),
                        FunctionImplementation::Constructor(_) => test_fn.ident.span(),
                    },
                    "test function cannot have arguments".into(),
                    "not allowed".into(),
                )
                .into());
            }
            if test_fn.fn_type.return_type() != &Type::Unit {
                let span = match &test_fn.implementation {
                    FunctionImplementation::Normal(item_fn) => match &item_fn.sig.output {
                        syn::ReturnType::Default => test_fn.ident.span(),
                        syn::ReturnType::Type(_, type_) => type_.span(),
                    },
                    FunctionImplementation::Constructor(_) => test_fn.ident.span(),
                };
                // TODO: allow and handle types that implement `std::process::Termination`.
                return Err(unsupported(&span, "non-unit return type").into());
            }
            let name = test_fn.ident.to_string();
            self.context.print_to_stdout(format!("test {name} ... "))?;
            stdout().flush()?;

            match call_function(&mut self.context, test_fn, Vec::new()) {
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
                self.context.print_to_stdout(format!("{err:#}\n\n"))?;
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
            anyhow::bail!("{failed} test(s) failed");
        }

        Ok(())
    }
}

impl Default for Interpreter {
    fn default() -> Self {
        Self::new()
    }
}
