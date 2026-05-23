use {
    crate::{
        context::EnumDef, method::Method, source::SourceId, span::SpanExt, type_::Type,
        value::Value,
    },
    anyhow::{Context, bail},
    std::{
        collections::{HashMap, hash_map},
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
    /// Root scope of a crate (::).
    /// Each crate has its own hierarchy of scopes.
    /// For now, we consider each package to only have one target.
    /// For current crate, it's the target currently being executed.
    /// For dependency crate, it's the lib target.
    Crate(PackageId),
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

#[derive(Debug)]
pub struct Binding {
    pub ident: Ident,
    pub value: Box<dyn Value>,
}

#[derive(Debug)]
pub struct Scope {
    /// TODO: impls, extern crates, ...
    pub kind: ScopePathComponent,
    pub child_scopes: HashMap<ScopePathComponent, Scope>,
    /// Type definitions introduced in this scope.
    pub type_defs: HashMap<Ident, EnumDef>,
    /// Methods introduced in this scope.
    pub methods: HashMap<(Type, String), Method>,
    /// Bindings introduced in this scope.
    pub bindings: Vec<Binding>,
}

impl Scope {
    pub fn new(kind: ScopePathComponent) -> Self {
        Self {
            kind,
            child_scopes: HashMap::new(),
            type_defs: HashMap::new(),
            methods: HashMap::new(),
            bindings: Vec::new(),
        }
    }
}

#[derive(Debug)]
pub struct Scopes(HashMap<PackageId, Scope>);

// TODO: cheaper construction and cloning
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ScopePath(pub Vec<ScopePathComponent>);

impl ScopePath {
    pub fn package(id: PackageId) -> Self {
        Self(vec![ScopePathComponent::Crate(id)])
    }

    pub fn join(&self, kind: ScopePathComponent) -> Self {
        let mut path = self.clone();
        path.0.push(kind);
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
}

impl Scopes {
    pub fn new(package_id: PackageId) -> Self {
        let scope = Scope::new(ScopePathComponent::Crate(package_id.clone()));
        Self([(package_id, scope)].into_iter().collect())
    }

    pub fn get(&self, path: &ScopePath) -> anyhow::Result<&Scope> {
        let (first, rest) = path.0.split_first().context("scope path is empty")?;
        let ScopePathComponent::Crate(package_id) = first else {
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
        let ScopePathComponent::Crate(package_id) = first else {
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

    pub fn parent_scope_visitor(&self, start_path: ScopePath) -> ParentScopeVisitor<'_> {
        ParentScopeVisitor {
            next_path: Some(start_path),
            scopes: self,
        }
    }

    pub fn add(
        &mut self,
        parent_scope_path: &ScopePath,
        scope_kind: ScopePathComponent,
    ) -> anyhow::Result<ScopePath> {
        let new_scope_path = parent_scope_path.join(scope_kind.clone());
        let entry = self
            .get_mut(parent_scope_path)?
            .child_scopes
            .entry(scope_kind.clone());
        let hash_map::Entry::Vacant(entry) = entry else {
            bail!("attempted to add duplicated scope {new_scope_path:?}");
        };
        entry.insert(Scope::new(scope_kind));
        Ok(new_scope_path)
    }
}

pub struct ParentScopeVisitor<'a> {
    next_path: Option<ScopePath>,
    scopes: &'a Scopes,
}

impl<'a> ParentScopeVisitor<'a> {
    pub fn next(&mut self) -> anyhow::Result<Option<&Scope>> {
        let Some(path) = self.next_path.take() else {
            return Ok(None);
        };
        self.next_path = path.parent();
        self.scopes.get(&path).map(Some)
    }
}

#[cfg(test)]
mod tests {
    use proc_macro2::Span;

    use super::*;

    #[test]
    fn test_scope_path_parent() {
        let root_path = ScopePath::package(PackageId::new("test".into()));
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
