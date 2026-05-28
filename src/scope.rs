use {
    crate::{
        definitions::{EnumDefinition, FunctionDefinition, ModuleDefinition},
        error::{Error, ErrorId},
        method::Method,
        source::SourceId,
        span::SpanExt,
        type_::Type,
    },
    anyhow::{Context, bail},
    proc_macro2::Span,
    std::{
        collections::{
            HashMap,
            hash_map::{self, Entry},
        },
        hash::Hash,
        ops::Range,
    },
    syn::{Ident, spanned::Spanned},
};

/// Unique identifier of a package (current crate or dependency crate),
/// as provided by cargo.
///
/// Examples:
/// * "https://github.com/rust-lang/crates.io-index#bitflags@1.0.4"
/// * "file:///path/to/my-package#0.1.0"
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct PackageId(String);

impl PackageId {
    pub fn new(id: String) -> Self {
        Self(id)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct UnnamedScopeId {
    byte_range: Range<usize>,
    source: Option<SourceId>,
}

impl UnnamedScopeId {
    pub fn from_spanned<T: Spanned>(spanned: &T) -> Self {
        let span = spanned.span();
        Self {
            byte_range: span.byte_range(),
            source: span.source().map(|s| s.id()),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[expect(dead_code, reason = "not all scopes have been implemented yet")]
pub enum ScopePathComponent {
    /// Root scope of a crate (`crate`).
    ///
    /// Each crate has its own hierarchy of scopes. This is the first component of any scope path.
    ///
    /// For now, we consider each package to only have one target.
    /// For the current crate, it's the target currently being executed.
    /// For a dependency crate, it's the lib target.
    ///
    /// Crate root contains items (e.g. modules, types, functions)
    /// declared directly on the top level of the main file (typically `lib.rs` or `main.rs`),
    /// as well as items brought in that scope by `use` statements.
    ///
    /// Note that it doesn't contain extern crates. Those can be referred to by starting
    /// a path with a crate name (e.g. `anyhow::Error`) or with `::` followed by a crate name
    /// (e.g. `::anyhow::Error`).
    PackageRoot(PackageId),
    /// Scope introduced by a module (`mod name { ... }` or `mod name;`).
    Module(Ident),
    /// Scope introduced by an `impl` block
    /// (`impl T { ... }` or `impl Tr for T { ... }`).
    Impl(UnnamedScopeId),
    /// Scope introduced by a function declaration (`fn x() { ... }`).
    Function(Ident),
    /// Scope introduced by a closure declaration (`|a| { ... }`).
    Closure(UnnamedScopeId),
    /// Scope introduced by a block (`{ ... }`), function body,
    /// `for`, `while`, `loop`, `if`, `else` keywords, match arms.
    /// Note: some items (e.g. `let` bindings) have limited scope within the block.
    /// Currently we're not creating an explicit `Scope` for each of them.
    Block(UnnamedScopeId),
}

impl ScopePathComponent {
    #[must_use]
    pub fn is_module(&self) -> bool {
        matches!(self, Self::Module(..))
    }

    #[must_use]
    pub fn is_package_root(&self) -> bool {
        matches!(self, Self::PackageRoot(..))
    }

    fn span(&self) -> Option<Span> {
        match self {
            ScopePathComponent::PackageRoot(_) => None,
            ScopePathComponent::Module(ident) => Some(ident.span()),
            ScopePathComponent::Impl(_) => None,
            ScopePathComponent::Function(ident) => Some(ident.span()),
            ScopePathComponent::Closure(_) => None,
            ScopePathComponent::Block(_) => None,
        }
    }

    pub fn eq_with_span(&self, other: &Self) -> bool {
        if self != other {
            return false;
        }

        // At this point they both should either have or not have a span.
        let Some(self_span) = self.span() else {
            return true;
        };
        let Some(other_span) = other.span() else {
            return true;
        };

        // Compare spans.
        self_span.byte_range() == other_span.byte_range() && self_span.file() == other_span.file()
    }
}

#[derive(Debug, Clone)]
pub enum TypeNamespaceItem {
    Module(ModuleDefinition),
    Enum(EnumDefinition),
}

impl TypeNamespaceItem {
    #[expect(dead_code)]
    pub fn as_module(&self) -> Option<&ModuleDefinition> {
        if let Self::Module(v) = self {
            Some(v)
        } else {
            None
        }
    }

    #[expect(dead_code)]
    pub fn as_enum(&self) -> Option<&EnumDefinition> {
        if let Self::Enum(v) = self {
            Some(v)
        } else {
            None
        }
    }
}

impl From<ModuleDefinition> for TypeNamespaceItem {
    fn from(value: ModuleDefinition) -> Self {
        Self::Module(value)
    }
}

impl From<EnumDefinition> for TypeNamespaceItem {
    fn from(value: EnumDefinition) -> Self {
        Self::Enum(value)
    }
}

#[derive(Debug, Clone)]
#[expect(dead_code)]
pub enum ValueNamespaceItem {
    EnumVariant,
    Function(Box<FunctionDefinition>),
}

impl From<FunctionDefinition> for ValueNamespaceItem {
    fn from(value: FunctionDefinition) -> Self {
        Self::Function(Box::new(value))
    }
}

#[derive(Debug, Clone)]
pub struct Namespace<ItemType> {
    items: HashMap<Ident, ItemType>,
}

impl<ItemType> Namespace<ItemType> {
    pub fn new() -> Self {
        Self {
            items: HashMap::new(),
        }
    }

    pub fn add(&mut self, ident: &Ident, item: impl Into<ItemType>) -> anyhow::Result<()> {
        match self.items.entry(ident.clone()) {
            Entry::Occupied(entry) => Err(Error::new(
                ErrorId::DuplicateName,
                ident,
                format!("the name `{}` is defined multiple times", ident),
            )
            .with_detail(
                &entry.key().span(),
                format!("previous definition of `{}` here", entry.key()),
            )
            .with_detail(&ident.span(), format!("`{}` redefined here", ident))
            .into()),
            Entry::Vacant(entry) => {
                entry.insert(item.into());
                Ok(())
            }
        }
    }

    pub fn get(&self, ident: &Ident) -> Option<&ItemType> {
        self.items.get(ident)
    }
}

#[derive(Debug)]
pub struct Scope {
    pub type_namespace: Namespace<TypeNamespaceItem>,
    pub value_namespace: Namespace<ValueNamespaceItem>,
    /// TODO: impls, extern crates, ...
    pub kind: ScopePathComponent,
    pub child_scopes: HashMap<ScopePathComponent, Scope>,
    /// Type definitions introduced in this scope.
    /// Methods introduced in this scope.
    pub methods: HashMap<(Type, String), Method>,
}

impl Scope {
    pub fn new(kind: ScopePathComponent) -> Self {
        Self {
            kind,
            type_namespace: Namespace::new(),
            value_namespace: Namespace::new(),
            child_scopes: HashMap::new(),
            methods: HashMap::new(),
        }
    }
}

#[derive(Debug)]
pub struct Scopes(HashMap<PackageId, Scope>);

// TODO: cheaper construction and cloning
/// The first component is always present and always is a `PackageRoot`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ScopePath(Vec<ScopePathComponent>);

impl ScopePath {
    pub fn new_package_root(id: PackageId) -> Self {
        Self(vec![ScopePathComponent::PackageRoot(id)])
    }

    pub fn join(&self, component: ScopePathComponent) -> Self {
        let mut path = self.clone();
        path.0.push(component);
        path
    }

    pub fn parent(&self) -> Option<Self> {
        let mut path = self.clone();
        if path.0.len() < 2 {
            return None;
        }
        path.0.pop()?;
        Some(path)
    }

    pub fn package_root(&self) -> ScopePath {
        let mut path = self.clone();
        path.0.truncate(1);
        path
    }

    pub fn current_module(&self) -> anyhow::Result<ScopePath> {
        let mut path = self.clone();
        loop {
            let last = path.0.last().with_context(|| {
                format!("scope path must start with package root, got: {:?}", self)
            })?;
            match last {
                ScopePathComponent::PackageRoot(_) | ScopePathComponent::Module(_) => {
                    return Ok(path);
                }
                ScopePathComponent::Impl(_)
                | ScopePathComponent::Function(_)
                | ScopePathComponent::Closure(_)
                | ScopePathComponent::Block(_) => {
                    path.0.pop().context("unexpected pop failure")?;
                }
            }
        }
    }

    pub fn last(&self) -> &ScopePathComponent {
        self.0.last().expect("empty scope path")
    }
}

impl Scopes {
    pub fn new(package_id: PackageId) -> Self {
        let scope = Scope::new(ScopePathComponent::PackageRoot(package_id.clone()));
        Self([(package_id, scope)].into_iter().collect())
    }

    pub fn get(&self, path: &ScopePath) -> anyhow::Result<&Scope> {
        let (first, rest) = path.0.split_first().context("scope path is empty")?;
        let ScopePathComponent::PackageRoot(package_id) = first else {
            bail!("scope path doesn't start with ScopeKind::Crate");
        };
        let mut scope = self
            .0
            .get(package_id)
            .with_context(|| format!("unknown package id: {package_id:?}"))?;
        for item in rest {
            scope = scope
                .child_scopes
                .get(item)
                .with_context(|| format!("scope {:?} not found in {:?}", item, scope.kind))?;
        }
        Ok(scope)
    }

    pub fn get_mut(&mut self, path: &ScopePath) -> anyhow::Result<&mut Scope> {
        let (first, rest) = path.0.split_first().context("scope path is empty")?;
        let ScopePathComponent::PackageRoot(package_id) = first else {
            bail!("scope path doesn't start with ScopeKind::Crate");
        };
        let mut scope = self
            .0
            .get_mut(package_id)
            .with_context(|| format!("unknown package id: {package_id:?}"))?;
        for item in rest {
            scope = scope
                .child_scopes
                .get_mut(item)
                .with_context(|| format!("scope {:?} not found in {:?}", item, scope.kind))?;
        }
        Ok(scope)
    }

    pub fn walker(&self, start_path: ScopePath) -> ScopeWalker<'_> {
        ScopeWalker {
            current_path: start_path,
            scopes: self,
        }
    }

    pub fn add(
        &mut self,
        parent_scope_path: &ScopePath,
        scope_kind: ScopePathComponent,
        span: &impl Spanned,
    ) -> anyhow::Result<ScopePath> {
        let new_scope_path = parent_scope_path.join(scope_kind.clone());
        let entry = self
            .get_mut(parent_scope_path)?
            .child_scopes
            .entry(scope_kind.clone());
        let hash_map::Entry::Vacant(entry) = entry else {
            // TODO: pretty display
            return Err(Error::single(
                ErrorId::DuplicateName,
                span,
                format!(
                    "{:?} already exists in `{:?}`",
                    scope_kind, parent_scope_path
                ),
                "duplicate name".into(),
            )
            .into());
        };
        entry.insert(Scope::new(scope_kind));
        Ok(new_scope_path)
    }

    pub fn add_if_needed(
        &mut self,
        parent_scope_path: &ScopePath,
        scope_kind: ScopePathComponent,
        span: &impl Spanned,
    ) -> anyhow::Result<ScopePath> {
        let new_scope_path = parent_scope_path.join(scope_kind.clone());
        let entry = self
            .get_mut(parent_scope_path)?
            .child_scopes
            .entry(scope_kind.clone());
        match entry {
            hash_map::Entry::Vacant(entry) => {
                entry.insert(Scope::new(scope_kind));
                Ok(new_scope_path)
            }
            hash_map::Entry::Occupied(entry) => {
                if entry.get().kind.eq_with_span(&scope_kind) {
                    Ok(new_scope_path)
                } else {
                    Err(Error::single(
                        ErrorId::DuplicateName,
                        span,
                        format!(
                            "{:?} already exists in `{:?}`",
                            scope_kind, parent_scope_path
                        ),
                        "duplicate name".into(),
                    )
                    .into())
                }
            }
        }
    }
}

pub struct ScopeWalker<'a> {
    current_path: ScopePath,
    scopes: &'a Scopes,
}

impl<'a> ScopeWalker<'a> {
    pub fn current(&mut self) -> anyhow::Result<&Scope> {
        self.scopes.get(&self.current_path)
    }

    pub fn go_to_parent(&mut self) -> bool {
        let new_path = self.current_path.parent();
        let ok = new_path.is_some();
        if let Some(new_path) = new_path {
            self.current_path = new_path;
        }
        ok
    }

    pub fn current_path(&self) -> &ScopePath {
        &self.current_path
    }
}

#[cfg(test)]
mod tests {
    use proc_macro2::Span;

    use super::*;

    #[test]
    fn test_scope_path_parent() {
        let root_path = ScopePath::new_package_root(PackageId::new("test".into()));
        let path = root_path.join(ScopePathComponent::Module(Ident::new(
            "test",
            Span::call_site(),
        )));

        let parent = path.parent();
        assert_eq!(parent, Some(root_path));

        let root_parent = parent.unwrap().parent();
        assert_eq!(root_parent, None);
    }
}
