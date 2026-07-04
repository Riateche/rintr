use {
    crate::{
        CORE_PACKAGE_ID,
        import::{Imports, ResolvedGlobImport},
        namespace::{MacroNamespaceItem, Namespace, TypeNamespaceItem, ValueNamespaceItem},
        scope_path::{ScopePath, ScopePathComponent},
        type_::Type,
    },
    indexmap::IndexMap,
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
    std::{
        cmp::Ordering,
        hash::{Hash, Hasher},
        ops::Range,
        sync::Arc,
    },
    syn::{Ident, spanned::Spanned},
};

#[derive(Clone, Eq, Serialize, Deserialize)]
pub struct UnnamedScopeId {
    byte_range: Range<usize>,
    #[serde(with = "serde_rc")]
    file_content: Arc<str>,
}

impl std::fmt::Debug for UnnamedScopeId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("UnnamedScopeId")
            .field("byte_range", &self.byte_range)
            .finish()
    }
}

impl Hash for UnnamedScopeId {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.byte_range.hash(state);
        Arc::as_ptr(&self.file_content).hash(state);
    }
}

impl PartialEq for UnnamedScopeId {
    fn eq(&self, other: &Self) -> bool {
        self.byte_range == other.byte_range && Arc::ptr_eq(&self.file_content, &other.file_content)
    }
}

impl UnnamedScopeId {
    pub fn from_spanned<T: Spanned>(spanned: &T) -> Self {
        Self::from_span(&spanned.span())
    }
    pub fn from_span(span: &Span) -> Self {
        Self {
            byte_range: span.byte_range(),
            file_content: span.file_content().clone(),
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
        Arc::as_ptr(&self.file_content)
            .addr()
            .cmp(&Arc::as_ptr(&other.file_content).addr())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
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

#[derive(Debug, Serialize, Deserialize)]
pub struct Scope {
    pub ident: Option<Ident>,
    pub path: ScopePath,
    pub imports: Imports,
    pub kind: ScopeKind,
    pub child_scopes: IndexMap<ScopePathComponent, Scope>,

    pub self_type: Option<Type>,
    pub type_namespace: Namespace<TypeNamespaceItem>,
    // TODO: remove?
    pub generics: Option<syn::Generics>,
    pub value_namespace: Namespace<ValueNamespaceItem>,
    pub macro_namespace: Namespace<MacroNamespaceItem>,
    pub glob_imports: Vec<ResolvedGlobImport>,
}

impl Default for Scope {
    fn default() -> Self {
        Self {
            ident: Default::default(),
            path: ScopePath::new_package_root(CORE_PACKAGE_ID.clone()),
            imports: Imports {
                imports: Vec::new(),
            },
            kind: ScopeKind::PackageRoot,
            self_type: None,
            generics: None,
            child_scopes: Default::default(),
            type_namespace: Default::default(),
            value_namespace: Default::default(),
            macro_namespace: Default::default(),
            glob_imports: Default::default(),
        }
    }
}

impl Scope {
    pub fn new(ident: Option<Ident>, path: ScopePath, kind: ScopeKind) -> Self {
        Self {
            ident,
            path,
            kind,
            imports: Imports::new(),
            child_scopes: IndexMap::new(),
            self_type: None,
            generics: None,
            type_namespace: Namespace::new(),
            value_namespace: Namespace::new(),
            macro_namespace: Namespace::new(),
            glob_imports: Vec::new(),
        }
    }
}
