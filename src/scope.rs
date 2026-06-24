use {
    crate::{
        import::{Imports, ResolvedGlobImport},
        namespace::{
            MacroNamespaceStage1Item, Namespace, TypeNamespaceItem, TypeNamespaceStage1Item,
            ValueNamespaceItem, ValueNamespaceStage1Item,
        },
        scope_path::{ScopePath, ScopePathComponent},
        source::SourceId,
        span::SpanExt,
    },
    proc_macro2::Span,
    std::{cmp::Ordering, collections::BTreeMap, ops::Range},
    syn::{Ident, spanned::Spanned},
};

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct UnnamedScopeId {
    byte_range: Range<usize>,
    source: Option<SourceId>,
}

impl UnnamedScopeId {
    pub fn from_spanned<T: Spanned>(spanned: &T) -> Self {
        Self::from_span(spanned.span())
    }
    pub fn from_span(span: Span) -> Self {
        Self {
            byte_range: span.byte_range(),
            source: span.source().map(|s| s.id()),
        }
    }
}

impl PartialOrd for UnnamedScopeId {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for UnnamedScopeId {
    fn cmp(&self, other: &Self) -> Ordering {
        match self.byte_range.start.cmp(&other.byte_range.start) {
            Ordering::Equal => {}
            ord => return ord,
        }
        match self.byte_range.end.cmp(&other.byte_range.end) {
            Ordering::Equal => {}
            ord => return ord,
        }
        self.source.cmp(&other.source)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ScopeKind {
    PackageRoot,
    Module,
    Impl,
    Function,
    Closure,
    Block,
    Trait,
    Type,
    MatchArm,
    ForLoop,
    IfThen,
    WhileLoop,
}

impl From<&'_ ScopePathComponent> for ScopeKind {
    fn from(value: &'_ ScopePathComponent) -> Self {
        match value {
            ScopePathComponent::Module(_) => Self::Module,
            ScopePathComponent::Impl(_) => Self::Impl,
            ScopePathComponent::Function(_) => Self::Function,
            ScopePathComponent::Closure(_) => Self::Closure,
            ScopePathComponent::Block(_) => Self::Block,
            ScopePathComponent::Trait(_) => Self::Trait,
            ScopePathComponent::Type(_) => Self::Type,
            ScopePathComponent::MatchArm(_) => Self::MatchArm,
            ScopePathComponent::ForLoop(_) => Self::ForLoop,
            ScopePathComponent::IfThen(_) => Self::IfThen,
            ScopePathComponent::WhileLoop(_) => Self::WhileLoop,
        }
    }
}

#[derive(Debug)]
pub struct Scope {
    pub ident: Option<Ident>,
    pub path: ScopePath,
    pub type_namespace: Namespace<TypeNamespaceItem>,
    pub value_namespace: Namespace<ValueNamespaceItem>,
    pub imports: Imports,
    /// TODO: impls, extern crates, ...
    #[expect(dead_code)]
    pub kind: ScopeKind,
    pub child_scopes: BTreeMap<ScopePathComponent, Scope>,

    pub type_namespace_stage1: Namespace<TypeNamespaceStage1Item>,
    pub value_namespace_stage1: Namespace<ValueNamespaceStage1Item>,
    pub macro_namespace_stage1: Namespace<MacroNamespaceStage1Item>,
    pub glob_imports: Vec<ResolvedGlobImport>,
}

impl Scope {
    pub fn new(ident: Option<Ident>, path: ScopePath, kind: ScopeKind) -> Self {
        Self {
            ident,
            path,
            kind,
            type_namespace: Namespace::new(),
            value_namespace: Namespace::new(),
            imports: Imports::new(),
            child_scopes: BTreeMap::new(),
            type_namespace_stage1: Namespace::new(),
            value_namespace_stage1: Namespace::new(),
            macro_namespace_stage1: Namespace::new(),
            glob_imports: Vec::new(),
        }
    }
}
