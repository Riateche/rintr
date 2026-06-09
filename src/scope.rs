use {
    crate::{
        definitions::{EnumDefinition, FunctionDefinition, ModuleDefinition},
        error::{Error, ErrorId},
        source::{Source, SourceId, SourceKind},
        span::{SpanExt, parse_tokens},
        struct_::StructDefinition,
        trait_::TraitDefinition,
        value::EnumValue,
    },
    anyhow::{Context, bail, ensure},
    derive_more::From,
    std::{
        collections::{
            HashMap,
            hash_map::{self, Entry},
        },
        fmt::Display,
        hash::Hash,
        ops::Range,
        sync::LazyLock,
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
pub struct PackageId {
    id: String,
    display: String,
}

pub static DEFAULT_PACKAGE_ID: LazyLock<PackageId> = LazyLock::new(|| PackageId {
    id: "rintr://default".into(),
    display: "crate".into(),
});
pub static CORE_PACKAGE_ID: LazyLock<PackageId> = LazyLock::new(|| PackageId {
    id: "rintr://core".into(),
    display: "core".into(),
});
pub static ALLOC_PACKAGE_ID: LazyLock<PackageId> = LazyLock::new(|| PackageId {
    id: "rintr://alloc".into(),
    display: "alloc".into(),
});
pub static STD_PACKAGE_ID: LazyLock<PackageId> = LazyLock::new(|| PackageId {
    id: "rintr://std".into(),
    display: "std".into(),
});

impl PackageId {
    #[allow(dead_code)]
    pub fn new(id: String, display: String) -> Self {
        Self { id, display }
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
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[expect(dead_code, reason = "not all scopes have been implemented yet")]
pub enum ScopePathComponent {
    /// Scope introduced by a module (`mod name { ... }` or `mod name;`).
    Module(Ident),
    /// Scope introduced by a type.
    Type(Ident),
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
    /// Scope introduced by a trait declaration.
    Trait(Ident),
}

impl ScopePathComponent {
    #[must_use]
    pub fn is_module(&self) -> bool {
        matches!(self, Self::Module(..))
    }
}

#[derive(Debug, Clone, From)]
pub enum TypeNamespaceItem {
    Module(ModuleDefinition),
    Enum(EnumDefinition),
    Struct(StructDefinition),
    Trait(TraitDefinition),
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

#[derive(Debug)]
pub enum ValueNamespaceItem {
    Function(Box<FunctionDefinition>),
    /// Unit struct (`struct A`).
    UnitStruct(StructDefinition),
    // TODO: place values in enum scope for each tuple/unit variant
    UnitVariant(EnumValue),
}

impl From<FunctionDefinition> for ValueNamespaceItem {
    fn from(value: FunctionDefinition) -> Self {
        Self::Function(Box::new(value))
    }
}

impl From<StructDefinition> for ValueNamespaceItem {
    fn from(value: StructDefinition) -> Self {
        Self::UnitStruct(value)
    }
}

impl From<EnumValue> for ValueNamespaceItem {
    fn from(value: EnumValue) -> Self {
        Self::UnitVariant(value)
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
            .with_detail(ident, format!("`{}` redefined here", ident))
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

/// See also: [Namespaces reference](https://doc.rust-lang.org/reference/names/namespaces.html)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(dead_code)]
pub enum NamespaceKind {
    Type,
    Value,
    Macro,
    Lifetime,
    Label,
}

#[derive(Debug)]
pub struct Scope {
    pub path: ScopePath,
    pub type_namespace: Namespace<TypeNamespaceItem>,
    pub value_namespace: Namespace<ValueNamespaceItem>,
    /// TODO: impls, extern crates, ...
    pub kind: ScopeKind,
    pub child_scopes: HashMap<ScopePathComponent, Scope>,
}

impl Scope {
    pub fn new(path: ScopePath, kind: ScopeKind) -> Self {
        Self {
            path,
            kind,
            type_namespace: Namespace::new(),
            value_namespace: Namespace::new(),
            child_scopes: HashMap::new(),
        }
    }
}

#[derive(Debug)]
pub struct Scopes(HashMap<PackageId, Scope>);

// TODO: cheaper construction and cloning

/// Unique identifier of a scope.
///
/// Each crate has its own hierarchy of scopes. `PackageId` identifies the package
/// (crate instance) this scope belongs to.
///
/// For now, we consider each package to only have one target.
/// For the current crate, it's the target currently being executed.
/// For a dependency crate, it's the lib target.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ScopePath {
    package_id: PackageId,
    components: Vec<ScopePathComponent>,
}

impl Display for ScopePath {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", &self.package_id.display)?;
        for component in &self.components {
            write!(f, "::")?;
            match component {
                // TODO: prettier display for unnamed blocks
                ScopePathComponent::Module(ident) => write!(f, "{}", ident)?,
                ScopePathComponent::Impl(id) => write!(f, "{:?}", id)?,
                ScopePathComponent::Function(ident) => write!(f, "{}", ident)?,
                ScopePathComponent::Closure(id) => write!(f, "{:?}", id)?,
                ScopePathComponent::Block(id) => write!(f, "{:?}", id)?,
                ScopePathComponent::Trait(ident) => write!(f, "{}", ident)?,
                ScopePathComponent::Type(ident) => write!(f, "{}", ident)?,
            }
        }
        Ok(())
    }
}

impl ScopePath {
    /// Constructs a root scope of a package. In that package, `crate` keyword refers to this scope.
    ///
    /// Crate root contains items (e.g. modules, types, functions)
    /// declared directly on the top level of the main file (typically `lib.rs` or `main.rs`),
    /// as well as items brought in that scope by `use` statements.
    ///
    /// Note that it doesn't contain extern crates. Those can be referred to by starting
    /// a path with a crate name (e.g. `anyhow::Error`) or with `::` followed by a crate name
    /// (e.g. `::anyhow::Error`).
    pub fn new_package_root(package_id: PackageId) -> Self {
        Self {
            package_id,
            components: Vec::new(),
        }
    }

    pub fn join(&self, component: ScopePathComponent) -> Self {
        let mut path = self.clone();
        path.components.push(component);
        path
    }

    pub fn parent(&self) -> Option<Self> {
        let mut path = self.clone();
        path.components.pop()?;
        Some(path)
    }

    pub fn package_root(&self) -> ScopePath {
        Self::new_package_root(self.package_id.clone())
    }

    /// Return the scope of the current module, or package root if there is no current module.
    pub fn current_module_or_root(&self) -> ScopePath {
        let mut path = self.clone();
        loop {
            let Some(last) = path.components.last() else {
                // Package root is considered a module
                return path;
            };
            match last {
                ScopePathComponent::Module(_) => {
                    return path;
                }
                ScopePathComponent::Impl(_)
                | ScopePathComponent::Function(_)
                | ScopePathComponent::Closure(_)
                | ScopePathComponent::Block(_)
                | ScopePathComponent::Trait(_)
                | ScopePathComponent::Type(_) => {
                    path.components.pop().expect("checked last() above");
                }
            }
        }
    }

    pub fn last(&self) -> Option<&ScopePathComponent> {
        self.components.last()
    }

    pub fn package_id(&self) -> &PackageId {
        &self.package_id
    }

    pub fn components(&self) -> &[ScopePathComponent] {
        &self.components
    }

    pub fn is_module(&self) -> bool {
        self.last().is_some_and(|c| c.is_module())
    }

    pub fn is_package_root(&self) -> bool {
        self.components.is_empty()
    }

    pub fn parse_std_module_path(path: &str) -> anyhow::Result<Self> {
        let tokens = parse_tokens(&Source::new(
            SourceKind::NamedFragment("<built-in>".into()),
            path.into(),
        ))
        .context("invalid path")?;
        let path: syn::Path = syn::parse2(tokens).context("invalid path")?;
        Self::parse_std_module_path_from_syn(&path)
    }

    pub fn parse_std_module_path_from_syn(path: &syn::Path) -> anyhow::Result<Self> {
        ensure!(
            path.segments.iter().all(|s| s.arguments.is_empty()),
            "unsupported path arguments"
        );
        let mut path_segments = path.segments.iter().map(|s| &s.ident);
        let crate_ = path_segments.next().context("empty scope")?;
        let package_id = match crate_.to_string().as_str() {
            "core" => CORE_PACKAGE_ID.clone(),
            "alloc" => ALLOC_PACKAGE_ID.clone(),
            "std" => STD_PACKAGE_ID.clone(),
            _ => bail!("unknown standard crate: {crate_:?}"),
        };
        let mut scope_path = ScopePath::new_package_root(package_id);
        for segment in path_segments {
            scope_path = scope_path.join(ScopePathComponent::Module(segment.clone()));
        }
        Ok(scope_path)
    }
}

impl Scopes {
    pub fn new(package_id: PackageId) -> Self {
        let scope = Scope::new(
            ScopePath::new_package_root(package_id.clone()),
            ScopeKind::PackageRoot,
        );
        Self([(package_id, scope)].into_iter().collect())
    }

    pub fn get(&self, path: &ScopePath) -> anyhow::Result<&Scope> {
        let mut scope = self
            .0
            .get(path.package_id())
            .with_context(|| format!("unknown package id: {:?}", path.package_id()))?;
        for item in path.components() {
            scope = scope
                .child_scopes
                .get(item)
                .with_context(|| format!("scope {:?} not found in {:?}", item, scope.path))?;
        }
        Ok(scope)
    }

    pub fn get_mut(&mut self, path: &ScopePath) -> anyhow::Result<&mut Scope> {
        let mut scope = self
            .0
            .get_mut(path.package_id())
            .with_context(|| format!("unknown package id: {:?}", path.package_id()))?;
        for item in path.components() {
            scope = scope
                .child_scopes
                .get_mut(item)
                .with_context(|| format!("scope {:?} not found in {:?}", item, scope.path))?;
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
        path_component: ScopePathComponent,
        span: &impl Spanned,
    ) -> anyhow::Result<ScopePath> {
        let new_scope_path = parent_scope_path.join(path_component.clone());
        let entry = self
            .get_mut(parent_scope_path)?
            .child_scopes
            .entry(path_component.clone());
        let hash_map::Entry::Vacant(entry) = entry else {
            // TODO: pretty display
            return Err(Error::single(
                ErrorId::DuplicateName,
                span,
                format!(
                    "{:?} already exists in `{:?}`",
                    path_component, parent_scope_path
                ),
                "duplicate name".into(),
            )
            .into());
        };
        entry.insert(Scope::new(new_scope_path.clone(), (&path_component).into()));
        Ok(new_scope_path)
    }

    pub fn add_if_needed(
        &mut self,
        parent_scope_path: &ScopePath,
        path_component: ScopePathComponent,
        span: &impl Spanned,
    ) -> anyhow::Result<ScopePath> {
        let new_scope_path = parent_scope_path.join(path_component.clone());
        let entry = self
            .get_mut(parent_scope_path)?
            .child_scopes
            .entry(path_component.clone());
        let kind = ScopeKind::from(&path_component);
        match entry {
            hash_map::Entry::Vacant(entry) => {
                entry.insert(Scope::new(new_scope_path.clone(), kind));
                Ok(new_scope_path)
            }
            hash_map::Entry::Occupied(entry) => {
                if entry.get().kind == kind {
                    Ok(new_scope_path)
                } else {
                    Err(Error::single(
                        ErrorId::DuplicateName,
                        span,
                        format!(
                            "{:?} already exists in `{:?}`",
                            path_component, parent_scope_path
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
    use {super::*, proc_macro2::Span};

    #[test]
    fn test_scope_path_parent() {
        let root_path = ScopePath::new_package_root(PackageId::new("test".into(), "test".into()));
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
