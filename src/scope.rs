use {
    crate::{
        CORE_PACKAGE_ID, FastIndexMap,
        definitions::{ConstParameter, Parameter},
        import::{Imports, ResolvedGlobImport},
        namespace::{MacroNamespaceItem, Namespace, TypeNamespaceItem, ValueNamespaceItem},
        scope_path::{ScopePath, ScopePathComponent},
        type_::{Type, TypeParameter},
    },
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

impl UnnamedScopeId {
    /// Position of the span, as a key.
    ///
    /// Not `Span::byte_range`: the `proc-macro2` fork stores spans as char offsets, so converting to bytes
    /// locks a mutex and walks a `BTreeMap` memo per call -- and this runs on every
    /// `child_scopes` probe. `start`/`end` only binary-search the line table, and are just as
    /// injective in `(lo, hi)`, which is what `Span`'s own `Eq` compares.
    fn position(&self) -> (usize, usize, usize, usize) {
        let (start, end) = (self.0.start(), self.0.end());
        (start.line, start.column, end.line, end.column)
    }

    fn file_ptr(&self) -> *const str {
        Arc::as_ptr(self.0.file_content())
    }
}

impl Hash for UnnamedScopeId {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.position().hash(state);
        self.file_ptr().hash(state);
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
        self.position()
            .cmp(&other.position())
            .then_with(|| self.file_ptr().addr().cmp(&other.file_ptr().addr()))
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
            ScopePathComponent::MatchArm { .. } => Self::MatchArm,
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
    pub child_scopes: FastIndexMap<ScopePathComponent, Scope>,

    pub self_type: Option<Type>,
    pub type_namespace: Namespace<TypeNamespaceItem>,
    /// Generic parameters introduced in this scope (e.g. `T` for scope `impl<T> {}`).
    /// Generic parameters do not participate in type namespace
    /// (they cannot be imported or referred to by path, and they do not conflict with
    /// other type items with the same name), but they participate in name resolution.
    pub params: Vec<Parameter>,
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
            params: Vec::new(),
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
            child_scopes: FastIndexMap::default(),
            self_type: None,
            params: Vec::new(),
            type_namespace: Namespace::new(),
            value_namespace: Namespace::new(),
            macro_namespace: Namespace::new(),
            glob_imports: Vec::new(),
        }
    }

    pub fn find_type_param(&self, name: &Ident) -> Option<&TypeParameter> {
        self.params
            .iter()
            .filter_map(|p| p.as_type())
            .find(|t| t.ident() == name)
    }

    pub fn find_const_param(&self, name: &Ident) -> Option<&ConstParameter> {
        self.params
            .iter()
            .filter_map(|p| p.as_const())
            .find(|t| t.ident() == name)
    }
}
