use std::{collections::HashMap, path::PathBuf};
use {
    derive_more::PartialEq,
    std::sync::atomic::{AtomicU64, Ordering},
};
use {
    serde::{Deserialize, Serialize},
    std::sync::{Arc, Weak},
};

// TODO: enforce uniqueness with deserializing?
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct SourceId(u64);

impl SourceId {
    pub fn create() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(1);
        Self(COUNTER.fetch_add(1, Ordering::Relaxed))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum SourceKind {
    File(PathBuf),
    NamedFragment(String),
    UnnamedFragment,
}

struct SourceInner {
    id: SourceId,
    kind: SourceKind,
    content: String,
}

#[derive(Clone)]
pub struct Source(Arc<SourceInner>);

impl std::hash::Hash for Source {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        Arc::as_ptr(&self.0).hash(state);
    }
}

impl PartialEq for Source {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}
impl Eq for Source {}

impl Source {
    pub fn new(kind: SourceKind, content: String) -> Self {
        Self(Arc::new(SourceInner {
            id: SourceId::create(),
            kind,
            content,
        }))
    }

    pub fn id(&self) -> SourceId {
        self.0.id
    }

    pub fn display_file(&self) -> String {
        match &self.0.kind {
            SourceKind::File(path) => path.display().to_string(),
            SourceKind::NamedFragment(name) => name.clone(),
            SourceKind::UnnamedFragment => format!("<unnamed fragment #{}>", self.0.id.0),
        }
    }

    pub fn content(&self) -> &str {
        &self.0.content
    }

    pub fn downgrade(&self) -> WeakSource {
        WeakSource(Arc::downgrade(&self.0))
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

#[derive(Debug, Clone)]
pub struct WeakSource(Weak<SourceInner>);

impl WeakSource {
    pub fn upgrade(&self) -> Option<Source> {
        self.0.upgrade().map(Source)
    }
}

pub struct SourceStorage {
    sources: HashMap<SourceId, Source>,
}

impl SourceStorage {
    pub fn new() -> Self {
        SourceStorage {
            sources: HashMap::new(),
        }
    }

    pub fn add(&mut self, kind: SourceKind, content: String) -> anyhow::Result<Source> {
        let source = Source::new(kind, content);
        self.sources.insert(source.id(), source.clone());
        Ok(source)
    }

    // TODO: do we even need to store them?
    #[expect(dead_code)]
    pub fn get(&self, source_id: SourceId) -> Option<&Source> {
        self.sources.get(&source_id)
    }
}
