mod builtins;
mod context;
mod error;
mod executor;
mod method;
mod source;
mod type_;
mod value;

use {
    crate::{
        context::InterpreterContext,
        executor::{execute_function, register_items, register_methods},
        source::{Source, SourceId},
    },
    anyhow::Context,
    proc_macro2::TokenStream,
    std::{
        io::{Write, stdout},
        path::{Path, PathBuf},
        str::FromStr,
    },
};

pub struct Interpreter {
    context: InterpreterContext,
}

impl Interpreter {
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        Self {
            context: InterpreterContext::new(),
        }
    }

    pub fn set_capture_stdout(&mut self, capture: bool) {
        self.context.capture_stdout = capture;
    }

    pub fn set_run_tests(&mut self, run_tests: bool) {
        self.context.run_tests = run_tests;
    }

    pub fn stdout(&self) -> &[u8] {
        &self.context.stdout
    }

    fn add_source(
        &mut self,
        file_path: Option<PathBuf>,
        content: String,
    ) -> anyhow::Result<SourceId> {
        self.context
            .source_storage
            .add(Source::new(file_path, content))
    }

    pub fn execute_file(&mut self, file_path: impl AsRef<Path>) -> anyhow::Result<()> {
        let file_path = file_path.as_ref().to_owned();
        let content = fs_err::read_to_string(&file_path)?;
        let source_id = self.add_source(Some(file_path), content.clone())?;
        self.execute_str_with_source_id(source_id, &content)
    }

    pub fn execute_str(&mut self, content: &str) -> anyhow::Result<()> {
        let source_id = self.add_source(None, content.into())?;
        self.execute_str_with_source_id(source_id, content)
    }

    fn parse_str(&self, content: &str) -> anyhow::Result<syn::File> {
        let tokens =
            TokenStream::from_str(content).map_err(|e| anyhow::anyhow!("lex error: {e}"))?;
        let ast: syn::File =
            syn::parse2(tokens).map_err(|e| anyhow::anyhow!("parse error: {e}"))?;

        Ok(ast)
    }

    fn execute_str_with_source_id(
        &mut self,
        source_id: SourceId,
        content: &str,
    ) -> anyhow::Result<()> {
        let ast = self.parse_str(content)?;
        register_items(&mut self.context, source_id, &ast.items)?;
        register_methods(&mut self.context, source_id, &ast.items)?;
        if self.context.run_tests {
            self.run_tests(source_id, &ast)?;
        } else {
            let main_fn = ast
                .items
                .iter()
                .find_map(|item| match item {
                    syn::Item::Fn(f) if f.sig.ident == "main" => Some(f),
                    _ => None,
                })
                .context("no `main` function found")?;

            execute_function(&mut self.context, source_id, main_fn)?;
        }
        Ok(())
    }

    fn run_tests(&mut self, source_id: SourceId, ast: &syn::File) -> anyhow::Result<()> {
        let test_fns: Vec<&syn::ItemFn> = ast
            .items
            .iter()
            .filter_map(|item| match item {
                syn::Item::Fn(f) if f.attrs.iter().any(|a| a.path().is_ident("test")) => Some(f),
                _ => None,
            })
            .collect();

        let count = test_fns.len();
        println!("running {count} test{}", if count == 1 { "" } else { "s" });

        let mut passed = 0usize;
        let mut failures: Vec<(String, anyhow::Error)> = Vec::new();

        for test_fn in &test_fns {
            let name = test_fn.sig.ident.to_string();
            print!("test {name} ... ");
            stdout().flush()?;

            match execute_function(&mut self.context, source_id, test_fn) {
                Ok(()) => {
                    println!("ok");
                    passed += 1;
                }
                Err(e) => {
                    println!("FAILED");
                    failures.push((name, e));
                }
            }
        }

        let failed = failures.len();
        println!();

        if !failures.is_empty() {
            println!("failures:");
            println!();
            for (name, err) in &failures {
                println!("---- {name} ----");
                println!("{err:#}");
                println!();
            }
            println!("failures:");
            for (name, _) in &failures {
                println!("    {name}");
            }
            println!();
        }

        let result = if failed == 0 { "ok" } else { "FAILED" };
        println!("test result: {result}. {passed} passed; {failed} failed;");

        if failed > 0 {
            anyhow::bail!("{failed} test(s) failed");
        }

        Ok(())
    }
}
