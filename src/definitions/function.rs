use syn::Ident;

use crate::{scope::ScopePath, type_::FnType};

#[derive(Debug, Clone)]
pub struct FunctionDefinition {
    pub syn_item: syn::ItemFn,
    pub fn_type: FnType,
    /// Definition scope. Used as a parent scope for the block when executing the function.
    pub scope: ScopePath,
}

impl FunctionDefinition {
    pub fn ident(&self) -> &Ident {
        &self.syn_item.sig.ident
    }
}
