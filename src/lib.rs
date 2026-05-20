use std::path::Path;
use std::str::FromStr;

pub use proc_macro2::TokenStream;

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
        let _ast: syn::File =
            syn::parse2(tokens).map_err(|e| anyhow::anyhow!("parse error: {e}"))?;
        todo!("evaluation not yet implemented")
    }
}
