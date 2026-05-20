use syn::Ident;

use crate::value::Value;

pub struct FunctionContext {
    // TODO: existing items, imports, etc.
    pub arguments: Vec<Binding>,
    pub scopes: Vec<ScopeContext>,
}

pub struct ScopeContext {
    pub bindings: Vec<Binding>,
}

pub struct Binding {
    pub ident: Ident,
    pub value: Box<dyn Value>,
}
