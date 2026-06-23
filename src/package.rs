use {
    crate::{
        definitions::ModuleDefinition,
        method::Method,
        package_id::PackageId,
        scope::{Scope, ScopeKind},
        scope_path::ScopePath,
        trait_::TraitImpl,
        type_::Type,
    },
    std::collections::BTreeMap,
    syn::Ident,
};

#[derive(Debug)]
pub struct PackageScopes {
    /// Virtual module definition of the root module (usually the content of
    /// `lib.rs` or `main.rs`).
    root_module: ModuleDefinition,
    /// Scope of `lib.rs` or `main.rs` (available as `crate` within the crate itself).
    /// It contains all child scopes within.
    root_scope: Scope,
    /// List of dependencies available to this package.
    dependencies: BTreeMap<String, PackageId>,
    /// Names available as `::crate_name` within this crate.
    /// In Rust 2018 or later, it's automatically populated from the list of
    /// dependencies. However, `extern crate` items can still modify it.
    extern_prelude: BTreeMap<Ident, PackageId>,
    /// Methods declared within this package.
    /// The key is `(receiver_type, ident)`.
    /// Methods can only be declared for a receiver type
    /// that belongs to the current package.
    methods: BTreeMap<(Type, String), Method>,
    /// Trait implementations contained within this package.
    /// The key is the type that implements the trait.
    /// Trait implementations follow the orphan rule:
    /// either the trait or at least one of the types
    /// in the implementation is defined in the current crate.
    /// See [docs](https://doc.rust-lang.org/reference/items/implementations.html)
    /// for more specific rules.
    trait_impls: BTreeMap<Type, Vec<TraitImpl>>,
}

impl PackageScopes {
    pub fn new(package_id: PackageId) -> Self {
        let root_path = ScopePath::new_package_root(package_id.clone());
        let root_scope = Scope::new(None, root_path.clone(), ScopeKind::PackageRoot);
        Self {
            root_module: ModuleDefinition {
                scope_path: root_path,
                syn_item: None,
            },
            root_scope,
            dependencies: BTreeMap::new(),
            extern_prelude: BTreeMap::new(),
            methods: BTreeMap::new(),
            trait_impls: BTreeMap::new(),
        }
    }

    pub fn root_module(&self) -> &ModuleDefinition {
        &self.root_module
    }

    pub fn root_scope(&self) -> &Scope {
        &self.root_scope
    }

    pub fn root_scope_mut(&mut self) -> &mut Scope {
        &mut self.root_scope
    }

    pub fn extern_prelude(&self) -> &BTreeMap<Ident, PackageId> {
        &self.extern_prelude
    }

    pub fn extern_prelude_mut(&mut self) -> &mut BTreeMap<Ident, PackageId> {
        &mut self.extern_prelude
    }

    pub fn methods(&self) -> &BTreeMap<(Type, String), Method> {
        &self.methods
    }

    pub fn methods_mut(&mut self) -> &mut BTreeMap<(Type, String), Method> {
        &mut self.methods
    }

    pub fn trait_impls(&self) -> &BTreeMap<Type, Vec<TraitImpl>> {
        &self.trait_impls
    }

    pub fn trait_impls_mut(&mut self) -> &mut BTreeMap<Type, Vec<TraitImpl>> {
        &mut self.trait_impls
    }

    pub fn dependencies(&self) -> &BTreeMap<String, PackageId> {
        &self.dependencies
    }

    pub fn dependencies_mut(&mut self) -> &mut BTreeMap<String, PackageId> {
        &mut self.dependencies
    }
}
