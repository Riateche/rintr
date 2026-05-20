use {crate::value::Value, syn::Ident};

pub struct InterpreterContext {
    pub capture_stdout: bool,
    pub stdout: Vec<u8>,
}

pub struct FunctionContext<'a> {
    pub interpreter: &'a mut InterpreterContext,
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
