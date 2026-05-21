use std::collections::HashMap;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use syn::Ident;

use anyhow::Context as _;

use crate::value::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SourceId(pub u32);

struct SourceInner {
    path: Option<PathBuf>,
    content: String,
}

#[derive(Clone)]
pub struct Source(Arc<SourceInner>);

impl Source {
    pub fn new(path: Option<PathBuf>, content: String) -> Self {
        Self(Arc::new(SourceInner { path, content }))
    }

    pub fn path(&self) -> Option<&Path> {
        self.0.path.as_deref()
    }

    pub fn content(&self) -> &str {
        &self.0.content
    }
}

impl fmt::Debug for Source {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Source")
            .field("path", &self.0.path)
            .field("content", &"<omitted>")
            .finish()
    }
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
