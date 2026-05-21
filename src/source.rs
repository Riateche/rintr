use std::collections::HashMap;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use cadd::ops::Cadd;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SourceId(u32);

impl SourceId {
    #[expect(dead_code)]
    pub fn id(&self) -> u32 {
        self.0
    }
}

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

pub struct SourceStorage {
    next_source_id: SourceId,
    sources: HashMap<SourceId, Source>,
}

impl SourceStorage {
    pub fn new() -> Self {
        SourceStorage {
            next_source_id: SourceId(1),
            sources: HashMap::new(),
        }
    }

    pub fn add(&mut self, source: Source) -> anyhow::Result<SourceId> {
        let source_id = self.next_source_id;
        self.next_source_id.0.cadd_assign(1)?;
        self.sources.insert(source_id, source);
        Ok(source_id)
    }

    pub fn get(&self, source_id: SourceId) -> Option<&Source> {
        self.sources.get(&source_id)
    }
}
