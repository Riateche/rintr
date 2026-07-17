use {
    crate::{
        Error, ErrorId,
        context::Digest,
        definitions::{InherentImplItem, TraitImpl},
        package_config::{PackageConfig, PackageDependencyConfig},
        package_id::PackageId,
        scope::{Scope, ScopeKind},
        scope_path::ScopePath,
        type_::Type,
    },
    anyhow::bail,
    indexmap::IndexMap,
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
    std::collections::{BTreeMap, btree_map},
    syn::Ident,
    tracing::error,
};

#[derive(Debug, Serialize, Deserialize)]
pub struct Package {
    config: PackageConfig,
    input_digest: Option<Digest>,

    /// Scope of `lib.rs` or `main.rs` (available as `crate` within the crate itself).
    /// It contains all child scopes within.
    root_scope: Scope,
    /// Names available as `::crate_name` within this crate.
    /// In Rust 2018 or later, it's automatically populated from the list of
    /// dependencies. However, `extern crate` items can still modify it.
    extern_prelude: IndexMap<Ident, PackageId>,
    /// Methods declared within this package.
    /// The key is `(receiver_type.to_searchable(), ident)`.
    /// Methods can only be declared for a receiver type
    /// that belongs to the current package.
    impl_items: IndexMap<(Type, String), Vec<InherentImplItem>>,
    /// Trait implementations contained within this package.
    /// The key is the type that implements the trait.
    /// Trait implementations follow the orphan rule:
    /// either the trait or at least one of the types
    /// in the implementation is defined in the current crate.
    /// See [docs](https://doc.rust-lang.org/reference/items/implementations.html)
    /// for more specific rules.
    trait_impls: IndexMap<Type, Vec<TraitImpl>>,
}

impl Package {
    pub fn new(config: PackageConfig, input_digest: Option<Digest>) -> anyhow::Result<Self> {
        let root_path = ScopePath::new_package_root(config.package_id.clone());
        let root_scope = Scope::new(None, root_path.clone(), ScopeKind::PackageRoot);
        let mut extern_prelude = IndexMap::new();

        for (name, dependency) in &config.dependencies {
            let ident = Ident::new(name, Span::call_site());
            if let indexmap::map::Entry::Vacant(entry) = extern_prelude.entry(ident) {
                entry.insert(dependency.package_id.clone());
            } else {
                error!(
                    "duplicate dependency {:?} in config of package {}",
                    name,
                    config.package_id.display()
                );
            }
        }

        Ok(Self {
            config,
            input_digest,
            root_scope,
            extern_prelude,
            impl_items: IndexMap::new(),
            trait_impls: IndexMap::new(),
        })
    }

    pub fn id(&self) -> &PackageId {
        &self.config.package_id
    }

    pub fn config(&self) -> &PackageConfig {
        &self.config
    }

    pub fn root_scope(&self) -> &Scope {
        &self.root_scope
    }

    pub fn root_scope_mut(&mut self) -> &mut Scope {
        &mut self.root_scope
    }

    pub fn extern_prelude(&self) -> &IndexMap<Ident, PackageId> {
        &self.extern_prelude
    }

    pub fn extern_prelude_mut(&mut self) -> &mut IndexMap<Ident, PackageId> {
        &mut self.extern_prelude
    }

    pub fn impl_items(&self) -> &IndexMap<(Type, String), Vec<InherentImplItem>> {
        &self.impl_items
    }

    pub fn trait_impls(&self) -> &IndexMap<Type, Vec<TraitImpl>> {
        &self.trait_impls
    }

    pub fn dependencies(&self) -> &BTreeMap<String, PackageDependencyConfig> {
        &self.config.dependencies
    }

    pub fn depends_on(&self, other: &PackageId) -> bool {
        self.config
            .dependencies
            .values()
            .any(|p| &p.package_id == other)
    }

    pub fn add_dependency(
        &mut self,
        name: &str,
        dependency: PackageDependencyConfig,
    ) -> anyhow::Result<()> {
        let entry = self.config.dependencies.entry(name.into());
        let btree_map::Entry::Vacant(entry) = entry else {
            bail!(
                "package {:?} already has a dependency named {:?}",
                self.config.package_id.display(),
                name
            );
        };
        entry.insert(dependency.clone());
        self.input_digest = None;

        let ident = Ident::new(name, Span::call_site());
        if let indexmap::map::Entry::Vacant(entry) = self.extern_prelude.entry(ident) {
            entry.insert(dependency.package_id.clone());
        } else {
            error!(
                "package {:?} already has an extern prelude item {:?}",
                self.config.package_id.display(),
                name
            );
        }

        Ok(())
    }

    pub fn input_digest(&self) -> Option<Digest> {
        self.input_digest
    }

    pub fn add_impl_item(&mut self, item: InherentImplItem) -> anyhow::Result<()> {
        let key = (
            item.self_type.to_searchable(),
            item.kind.ident().to_string(),
        );
        let items = self.impl_items.entry(key).or_default();
        if let Some(old_item) = items
            .iter()
            .find(|other_item| other_item.self_type == item.self_type)
        {
            bail!(
                Error::new_empty(
                    ErrorId::DuplicateName,
                    item.kind.ident(),
                    format!("duplicate definitions with name `{}`", item.kind.ident()),
                )
                .with_detail(
                    old_item.kind.ident(),
                    format!("other definition for `{}`", old_item.kind.ident()),
                )
                .with_detail(
                    item.kind.ident(),
                    format!("duplicate definitions for `{}`", item.kind.ident()),
                )
            );
        }
        items.push(item);
        Ok(())
    }

    pub fn add_trait_impl(&mut self, trait_impl: TraitImpl) -> anyhow::Result<()> {
        // TODO: check impl conflicts
        self.trait_impls
            .entry(trait_impl.self_type().to_searchable())
            .or_default()
            .push(trait_impl);
        Ok(())
    }
}
