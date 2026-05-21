mod context;
mod executor;
mod type_;
mod value;

use {
    crate::{context::InterpreterContext, executor::execute_function},
    anyhow::{Context, anyhow},
    proc_macro2::TokenStream,
    std::{
        io::{Write, stdout},
        path::Path,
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
            context: InterpreterContext {
                capture_stdout: false,
                stdout: Vec::new(),
            },
        }
    }

    pub fn set_capture_stdout(&mut self, capture: bool) {
        self.context.capture_stdout = capture;
    }

    pub fn stdout(&self) -> &[u8] {
        &self.context.stdout
    }

    pub fn execute_file(&mut self, file_path: impl AsRef<Path>) -> anyhow::Result<()> {
        let source = std::fs::read_to_string(file_path)?;
        let tokens =
            TokenStream::from_str(&source).map_err(|e| anyhow::anyhow!("lex error: {e}"))?;
        let ast: syn::File =
            syn::parse2(tokens).map_err(|e| anyhow::anyhow!("parse error: {e}"))?;

        let main_fn = ast
            .items
            .iter()
            .find_map(|item| match item {
                syn::Item::Fn(f) if f.sig.ident == "main" => Some(f),
                _ => None,
            })
            .context("no `main` function found")?;

        execute_function(&mut self.context, main_fn)?;
        Ok(())
    }

    pub fn run_tests(&mut self, file_path: impl AsRef<Path>) -> anyhow::Result<()> {
        let source = std::fs::read_to_string(&file_path)?;
        let tokens =
            TokenStream::from_str(&source).map_err(|e| anyhow::anyhow!("lex error: {e}"))?;
        let ast: syn::File =
            syn::parse2(tokens).map_err(|e| anyhow::anyhow!("parse error: {e}"))?;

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

            let mut test_context = InterpreterContext {
                capture_stdout: true,
                stdout: Vec::new(),
            };

            match execute_function(&mut test_context, test_fn) {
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
