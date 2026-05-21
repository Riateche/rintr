use {
    crate::value::Value,
    anyhow::Context as _,
    std::{collections::HashMap, path::PathBuf},
    syn::Ident,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SourceId(pub u32);

#[derive(Debug, Clone)]
pub struct Source {
    pub path: Option<PathBuf>,
    pub content: String,
}

pub struct InterpreterContext {
    pub next_source_id: SourceId,
    pub sources: HashMap<SourceId, Source>,

    pub capture_stdout: bool,
    pub stdout: Vec<u8>,
}

impl InterpreterContext {
    pub fn new() -> Self {
        InterpreterContext {
            next_source_id: SourceId(1),
            sources: HashMap::new(),
            capture_stdout: false,
            stdout: Vec::new(),
        }
    }
}

pub struct FunctionContext<'a> {
    pub source_id: SourceId,
    pub interpreter: &'a mut InterpreterContext,
    // TODO: existing items, imports, etc.
    pub arguments: Vec<Binding>,
    pub scopes: Vec<ScopeContext>,
}

impl<'a> FunctionContext<'a> {
    pub fn source(&self) -> anyhow::Result<&Source> {
        self.interpreter
            .sources
            .get(&self.source_id)
            .context("invalid source id in context")
    }
}

pub struct ScopeContext {
    pub bindings: Vec<Binding>,
}

pub struct Binding {
    pub ident: Ident,
    pub value: Box<dyn Value>,
}
