use {
    crate::{
        CORE_PACKAGE_ID,
        definitions::{Bounds, TypeParameter},
        import::{Imports, ResolvedGlobImport},
        namespace::{MacroNamespaceItem, Namespace, TypeNamespaceItem, ValueNamespaceItem},
        scope_path::{ScopePath, ScopePathComponent},
        type_::Type,
    },
    indexmap::IndexMap,
    parking_lot::Mutex,
    proc_macro2::{LineColumn, Span},
    serde::{Deserialize, Serialize},
    std::{
        cmp::Ordering,
        hash::{Hash, Hasher},
        sync::Arc,
    },
    syn::{Ident, spanned::Spanned},
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnnamedScopeId(Span);

impl std::fmt::Display for UnnamedScopeId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let file = self.0.file();
        let LineColumn {
            line: l1,
            column: c1,
        } = self.0.start();
        let LineColumn {
            line: l2,
            column: c2,
        } = self.0.end();
        write!(f, "{file}:{l1}:{c1}..{l2}:{c2}")
    }
}

impl Hash for UnnamedScopeId {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.0.byte_range().hash(state);
        Arc::as_ptr(self.0.file_content()).hash(state);
    }
}

impl UnnamedScopeId {
    pub fn from_spanned<T: Spanned>(spanned: &T) -> Self {
        Self::from_span(&spanned.span())
    }
    pub fn from_span(span: &Span) -> Self {
        Self(span.clone())
    }
}

impl PartialOrd for UnnamedScopeId {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for UnnamedScopeId {
    fn cmp(&self, other: &Self) -> Ordering {
        match self.0.byte_range().start.cmp(&other.0.byte_range().start) {
            Ordering::Equal => {}
            ord => return ord,
        }
        match self.0.byte_range().end.cmp(&other.0.byte_range().end) {
            Ordering::Equal => {}
            ord => return ord,
        }
        Arc::as_ptr(self.0.file_content())
            .addr()
            .cmp(&Arc::as_ptr(other.0.file_content()).addr())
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
    /// Generic parameters introduced in this scope (e.g. `T` for scope `impl<T> {}`).
    /// Generic parameters do not participate in type namespace
    /// (they cannot be imported or referred to by path, and they do not conflict with
    /// other type items with the same name), but they participate in name resolution.
    pub type_params: Vec<TypeParameter>,
    pub bounds: Mutex<Option<Bounds>>,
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
            type_params: Vec::new(),
            bounds: Mutex::new(None),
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
            type_params: Vec::new(),
            bounds: Mutex::new(None),
            type_namespace: Namespace::new(),
            value_namespace: Namespace::new(),
            macro_namespace: Namespace::new(),
            glob_imports: Vec::new(),
        }
    }

    pub fn find_generic_param(&self, name: &Ident) -> Option<&TypeParameter> {
        self.type_params.iter().find(|t| t.ident() == name)
    }

    pub fn bounds(&self) -> Option<Bounds> {
        self.bounds.lock().clone()
    }

    pub fn set_bounds(&self, bounds: Bounds) {
        *self.bounds.lock() = Some(bounds);
    }
}
