use {
    crate::{
        CORE_PACKAGE_ID, FastIndexMap,
        definitions::{ConstParameter, Parameter},
        import::{Imports, ResolvedGlobImport},
        namespace::{MacroNamespaceItem, Namespace, TypeNamespaceItem, ValueNamespaceItem},
        scope_path::{ScopePath, ScopePathComponent},
        type_::{LifetimeParameter, Type, TypeParameter},
    },
    serde::{Deserialize, Serialize},
    syn::Ident,
};

/// Identity of a scope that has no name of its own.
///
/// A position, not a source location. A scope used to be keyed by the span of the syntax
/// that opened it, which is neither unique -- every `Span::call_site()` is the same empty
/// span, so any two synthesized nodes collided -- nor stable under the transformations that
/// run before scope initialization.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum UnnamedScopeId {
    /// Position among the parent scope's children.
    ///
    /// Assigned by [`Packages::add_unnamed_scope`], the only place a scope is created, so
    /// no other stage can mint one.
    ///
    /// [`Packages::add_unnamed_scope`]: crate::packages::Packages::add_unnamed_scope
    Child(u32),
    /// Position among the scopes one body's desugarings generated.
    ///
    /// Generated code has no node in the source to be positioned against, and analysis --
    /// where a desugaring runs -- cannot create a scope: it holds no mutable access to the
    /// scope tree. So these scopes are not in the tree, and nothing resolves a path in one.
    /// Keeping them in their own variant is what stops one standing for a real scope.
    Generated(u32),
}

impl UnnamedScopeId {
    /// The id the next unnamed child of `parent` gets.
    pub(crate) fn next_in(parent: &Scope) -> Self {
        Self::Child(parent.child_scopes.len() as u32)
    }

    /// The id for the `index`th scope generated while analysing one body.
    pub fn generated(index: u32) -> Self {
        Self::Generated(index)
    }
}

impl std::fmt::Display for UnnamedScopeId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Child(index) => write!(f, "{index}"),
            Self::Generated(index) => write!(f, "generated {index}"),
        }
    }
}

/// Kind of a scope that has no name of its own.
///
/// Says what to create without saying which one it is: the id comes from the parent, so that
/// creating a scope and naming it are one step.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum UnnamedScopeKind {
    Impl,
    Closure,
    MatchArm,
    ForLoop,
    IfThen,
    WhileLoop,
    Block,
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
    /// Lifetime parameters introduced in this scope (e.g. `'a` for scope `impl<'a> {}`).
    ///
    /// Not among `params`: those are matched by position against the arguments an item is
    /// given, and lifetime arguments are kept apart from those. Lifetimes are a namespace
    /// of their own anyway.
    pub lifetime_params: Vec<LifetimeParameter>,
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
            lifetime_params: Vec::new(),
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
            lifetime_params: Vec::new(),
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

    pub fn find_lifetime_param(&self, name: &Ident) -> Option<&LifetimeParameter> {
        self.lifetime_params
            .iter()
            .find(|parameter| parameter.ident() == name)
    }

    pub fn find_const_param(&self, name: &Ident) -> Option<&ConstParameter> {
        self.params
            .iter()
            .filter_map(|p| p.as_const())
            .find(|t| t.ident() == name)
    }
}
