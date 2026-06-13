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

pub use crate::error::{Error, ErrorBuilder, ErrorId};
use crate::scope::{DEFAULT_PACKAGE_ID, resolve_imports};

use {
    crate::{
        context::InterpreterContext,
        executor::{execute_module, function},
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

    pub fn execute_file(&mut self, file_path: impl AsRef<Path>) -> anyhow::Result<()> {
        let file_path = file_path.as_ref().to_owned();
        let content = fs_err::read_to_string(&file_path)?;
        let source = self
            .context
            .source_storage
            .add(SourceKind::File(file_path.clone()), content)?;
        self.execute_str_from_source(&source)
    }

    pub fn execute_str(&mut self, name: Option<String>, content: &str) -> anyhow::Result<()> {
        let kind = if let Some(name) = name {
            SourceKind::NamedFragment(name)
        } else {
            SourceKind::UnnamedFragment
        };
        let source = self.context.source_storage.add(kind, content.into())?;
        self.execute_str_from_source(&source)
    }

    fn execute_str_from_source(&mut self, source: &Source) -> anyhow::Result<()> {
        let tokens = parse_tokens(source)?;
        let ast: syn::File =
            syn::parse2(tokens).map_err(|e| anyhow::anyhow!("parse error: {e}"))?;

        let scope_path = self.context.default_scope_path.clone();
        execute_module(&mut self.context, &scope_path, &ast.items)?;
        resolve_imports(&mut self.context, &DEFAULT_PACKAGE_ID)?;
        if self.context.run_tests {
            self.run_tests(&ast)?;
        } else {
            // TODO: call main() via execute_function_call
            let main_fn = ast
                .items
                .iter()
                .find_map(|item| match item {
                    syn::Item::Fn(f) if f.sig.ident == "main" => Some(f),
                    _ => None,
                })
                .context("no `main` function found")?;

            function::execute_function(&mut self.context, &scope_path, main_fn)?;
        }
        Ok(())
    }

    fn run_tests(&mut self, ast: &syn::File) -> anyhow::Result<()> {
        let test_fns: Vec<&syn::ItemFn> = ast
            .items
            .iter()
            .filter_map(|item| match item {
                syn::Item::Fn(f) if f.attrs.iter().any(|a| a.path().is_ident("test")) => Some(f),
                _ => None,
            })
            .collect();

        let count = test_fns.len();
        self.context.print_to_stdout(format!(
            "running {count} test{}\n",
            if count == 1 { "" } else { "s" }
        ))?;

        let mut passed = 0usize;
        let mut failures: Vec<(String, anyhow::Error)> = Vec::new();

        let scope_path = self.context.default_scope_path.clone();
        for test_fn in &test_fns {
            let name = test_fn.sig.ident.to_string();
            self.context.print_to_stdout(format!("test {name} ... "))?;
            stdout().flush()?;

            match function::execute_function(&mut self.context, &scope_path, test_fn) {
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
