use std::collections::HashMap;
use std::fmt;
use std::fmt::Display;
use std::path::PathBuf;
use std::sync::Arc;

use cadd::ops::Cadd;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum SourceId {
    File(PathBuf),
    Unnamed(u32),
}

impl Display for SourceId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SourceId::File(path) => write!(f, "{}", path.display()),
            SourceId::Unnamed(id) => write!(f, "<unnamed fragment #{id}>"),
        }
    }
}

struct SourceInner {
    id: SourceId,
    content: String,
}

#[derive(Clone)]
pub struct Source(Arc<SourceInner>);

impl Source {
    pub fn new_file(path: PathBuf, content: String) -> Self {
        Self(Arc::new(SourceInner {
            id: SourceId::File(path),
            content,
        }))
    }

    pub fn new_unnamed(id: u32, content: String) -> Self {
        Self(Arc::new(SourceInner {
            id: SourceId::Unnamed(id),
            content,
        }))
    }

    pub fn id(&self) -> &SourceId {
        &self.0.id
    }

    pub fn content(&self) -> &str {
        &self.0.content
    }
}

impl std::fmt::Debug for Source {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Source")
            .field("id", &self.0.id)
            .field("content", &"...")
            .finish()
    }
}

pub struct SourceStorage {
    next_unnamed_source_id: u32,
    sources: HashMap<SourceId, Source>,
}

impl SourceStorage {
    pub fn new() -> Self {
        SourceStorage {
            next_unnamed_source_id: 1,
            sources: HashMap::new(),
        }
    }

    pub fn add_file(&mut self, path: PathBuf, content: String) -> anyhow::Result<Source> {
        let source = Source::new_file(path, content);
        self.sources.insert(source.id().clone(), source.clone());
        Ok(source)
    }

    pub fn add_unnamed(&mut self, content: String) -> anyhow::Result<Source> {
        let source = Source::new_unnamed(self.next_unnamed_source_id, content);
        self.next_unnamed_source_id.cadd_assign(1)?;
        self.sources.insert(source.id().clone(), source.clone());
        Ok(source)
    }

    // TODO: do we even need to store them?
    #[expect(dead_code)]
    pub fn get(&self, source_id: SourceId) -> Option<&Source> {
        self.sources.get(&source_id)
    }
}
