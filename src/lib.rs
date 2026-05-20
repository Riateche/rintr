mod context;
mod executor;
mod type_;
mod value;

use {
    crate::executor::execute_function,
    anyhow::Context,
    proc_macro2::TokenStream,
    std::{path::Path, str::FromStr},
};

pub struct Interpreter {}

impl Interpreter {
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        Self {}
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

        execute_function(main_fn)?;

        todo!("evaluation of `main` not yet implemented")
    }
}
