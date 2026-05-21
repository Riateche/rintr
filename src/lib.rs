mod context;
mod executor;
mod type_;
mod value;

use {
    crate::{context::InterpreterContext, executor::execute_function},
    anyhow::Context,
    proc_macro2::TokenStream,
    std::{path::Path, str::FromStr},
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
        self.execute_str(&source)
    }

    pub fn execute_str(&mut self, source: &str) -> anyhow::Result<()> {
        let tokens =
            TokenStream::from_str(source).map_err(|e| anyhow::anyhow!("lex error: {e}"))?;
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
}
