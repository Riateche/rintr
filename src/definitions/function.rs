use std::sync::Arc;

use proc_macro2::Span;

use crate::{scope::ScopePath, syntax::Ident2, type_::FnType, value::ValueBox};

#[derive(Debug, Clone)]
pub struct FunctionDefinition {
    pub ident: Ident2,
    pub implementation: FunctionImplementation,
    pub fn_type: FnType,
    /// Definition scope. Used as a parent scope for the block when executing the function.
    pub scope: ScopePath,
}

#[derive(Debug, Clone)]
pub enum FunctionImplementation {
    Normal(Arc<syn::ItemFn>),
    Constructor(Constructor),
}

#[derive(Clone)]
pub struct Constructor {
    pub ident: Ident2,
    pub function: ConstructorFn,
}

impl std::fmt::Debug for Constructor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Constructor")
            .field("ident", &self.ident)
            .finish()
    }
}

type ConstructorFn = Arc<dyn Fn(Vec<(Span, ValueBox)>) -> ValueBox + Send + Sync>;
