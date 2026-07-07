use {
    crate::{
        CORE_PACKAGE_ID,
        definitions::{ImplItem, MethodItem, TraitImpl},
        error::{Error, ErrorId, unsupported},
        package::Package,
        package_config::PackageDependencyConfig,
        package_id::{LANGUAGE_PRELUDE_PACKAGE_ID, PackageId},
        scope::Scope,
        scope_path::{ScopePath, ScopePathComponent},
        scope_walker::ScopeWalker,
        type_::Type,
    },
    anyhow::{Context, bail},
    indexmap::IndexMap,
    std::collections::BTreeMap,
    syn::{Ident, spanned::Spanned},
};

#[derive(Debug, Default)]
pub struct Scopes(IndexMap<PackageId, Package>);

impl Scopes {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn get(&self, path: &ScopePath) -> anyhow::Result<&Scope> {
        let mut scope = self
            .0
            .get(path.package_id())
            .with_context(|| format!("unknown package id: {:?}", path.package_id()))?
            .root_scope();
        for item in path.components() {
            scope = scope
                .child_scopes
                .get(item)
                .with_context(|| format!("scope {} not found in {}", item, scope.path))?;
        }
        Ok(scope)
    }

    pub fn get_mut(&mut self, path: &ScopePath) -> anyhow::Result<&mut Scope> {
        let mut scope = self
            .0
            .get_mut(path.package_id())
            .with_context(|| format!("unknown package id: {:?}", path.package_id()))?
            .root_scope_mut();
        for item in path.components() {
            scope = scope
                .child_scopes
                .get_mut(item)
                .with_context(|| format!("scope {} not found in {}", item, scope.path))?;
        }
        Ok(scope)
    }

    pub fn walker(&self, start_path: ScopePath) -> ScopeWalker<'_> {
        ScopeWalker::new(self, start_path)
    }

    pub fn package_as_dependency_config(
        &self,
        package_id: &PackageId,
    ) -> anyhow::Result<PackageDependencyConfig> {
        let digest = self
            .0
            .get(package_id)
            .with_context(|| format!("unknown package id: {package_id:?}"))?
            .input_digest();
        Ok(PackageDependencyConfig {
            package_id: package_id.clone(),
            digest,
        })
    }

    pub fn add_package(&mut self, package: Package) -> anyhow::Result<()> {
        let entry = self.0.entry(package.id().clone());
        let indexmap::map::Entry::Vacant(entry) = entry else {
            bail!("package {:?} already exists", package.id());
        };
        entry.insert(package);
        Ok(())
    }

    pub fn has_package(&self, package_id: &PackageId) -> bool {
        self.0.contains_key(package_id)
    }

    pub fn package(&self, package_id: &PackageId) -> anyhow::Result<&Package> {
        self.0
            .get(package_id)
            .with_context(|| format!("unknown package id: {package_id:?}"))
    }

    pub fn remove_package(&mut self, package_id: &PackageId) -> anyhow::Result<()> {
        if !self.has_package(package_id) {
            bail!("package not found: {}", package_id.display());
        }
        if self.0.values().any(|p| p.depends_on(package_id)) {
            bail!(
                "cannot remove package {} because other packages depend on it",
                package_id.display()
            );
        }
        self.0.swap_remove(package_id);
        Ok(())
    }

    pub fn add_dependency(
        &mut self,
        dependant: &PackageId,
        dependency: &PackageId,
        dependency_crate_name: &str,
    ) -> anyhow::Result<()> {
        let dependency_config = self.package_as_dependency_config(dependency)?;
        let package = self
            .0
            .get_mut(dependant)
            .with_context(|| format!("unknown package id: {dependant:?}"))?;
        package.add_dependency(dependency_crate_name, dependency_config)?;
        Ok(())
    }

    pub fn dependencies(
        &self,
        package_id: &PackageId,
    ) -> anyhow::Result<&BTreeMap<String, PackageDependencyConfig>> {
        self.0
            .get(package_id)
            .with_context(|| format!("unknown package id: {package_id:?}"))
            .map(|v| v.dependencies())
    }

    pub fn add_scope(
        &mut self,
        parent_scope_path: &ScopePath,
        path_component: ScopePathComponent,
        span: &impl Spanned,
    ) -> anyhow::Result<ScopePath> {
        let ident = match &path_component {
            ScopePathComponent::Module(ident)
            | ScopePathComponent::Type(ident)
            | ScopePathComponent::Function(ident)
            | ScopePathComponent::Trait(ident) => Some(ident.clone()),
            ScopePathComponent::Impl(_)
            | ScopePathComponent::Closure(_)
            | ScopePathComponent::MatchArm(_)
            | ScopePathComponent::ForLoop(_)
            | ScopePathComponent::IfThen(_)
            | ScopePathComponent::WhileLoop(_)
            | ScopePathComponent::Block(_) => None,
        };
        let new_scope_path = parent_scope_path.join(path_component.clone());
        let entry = self
            .get_mut(parent_scope_path)?
            .child_scopes
            .entry(path_component.clone());
        let entry = match entry {
            indexmap::map::Entry::Vacant(entry) => entry,
            indexmap::map::Entry::Occupied(entry) => {
                let ident = ident.context("attempted to create duplicate unnamed scope")?;
                let error = Error::new_empty(
                    ErrorId::DuplicateName,
                    span,
                    format!("the name `{}` is defined multiple times", ident),
                );
                let error = if let Some(ident) = &entry.get().ident {
                    error
                        .with_detail(&ident, format!("previous definition of `{}` here", ident))
                        .with_detail(span, format!("`{}` redefined here", ident))
                } else {
                    error.with_detail(span, format!("`{}` redefined here", ident))
                };
                bail!(error);
            }
        };
        entry.insert(Scope::new(
            ident,
            new_scope_path.clone(),
            (&path_component).into(),
        ));
        Ok(new_scope_path)
    }

    pub fn extern_prelude(
        &self,
        package_id: &PackageId,
    ) -> anyhow::Result<&IndexMap<Ident, PackageId>> {
        self.0
            .get(package_id)
            .with_context(|| format!("unknown package id: {package_id:?}"))
            .map(|v| v.extern_prelude())
    }

    pub fn add_extern_prelude_item(
        &mut self,
        package_id: &PackageId,
        ident: Ident,
        target_package_id: PackageId,
    ) -> anyhow::Result<()> {
        let package = self
            .0
            .get_mut(package_id)
            .with_context(|| format!("unknown package id: {package_id:?}"))?;
        if package_id != &target_package_id
            && !package
                .dependencies()
                .values()
                .any(|d| d.package_id == target_package_id)
        {
            bail!("cannot add extern prelude item referencing unreachable package");
        }
        // Overwriting existing item is permitted.
        package
            .extern_prelude_mut()
            .insert(ident, target_package_id);
        Ok(())
    }

    pub fn add_impl_item(&mut self, package_id: &PackageId, item: ImplItem) -> anyhow::Result<()> {
        let package = self
            .0
            .get_mut(package_id)
            .with_context(|| format!("unknown package id: {package_id:?}"))?;
        let key = (
            item.self_type.to_searchable(),
            item.kind.ident().to_string(),
        );
        if item.kind.ident() == "new" {
            println!(
                "registered method new in {} for type {}",
                package_id.display(),
                key.0
            );
        }
        let items = package.methods_mut().entry(key).or_default();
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

    pub fn add_trait_impl(
        &mut self,
        package_id: &PackageId,
        trait_impl: TraitImpl,
    ) -> anyhow::Result<()> {
        let package = self
            .0
            .get_mut(package_id)
            .with_context(|| format!("unknown package id: {package_id:?}"))?;
        // TODO: check impl conflicts
        package
            .trait_impls_mut()
            .entry(trait_impl.self_type().clone())
            .or_default()
            .push(trait_impl);
        Ok(())
    }

    pub fn associated_item<'a>(
        &'a self,
        self_type: &Type,
        ident: &Ident,
    ) -> anyhow::Result<Option<&'a ImplItem>> {
        println!("searching for item on type {self_type}");
        let receiver_owner_package = self_type.owner_package();
        let mut possible_packages = vec![receiver_owner_package];
        if receiver_owner_package == &*LANGUAGE_PRELUDE_PACKAGE_ID {
            possible_packages.push(&*CORE_PACKAGE_ID);
        }
        let self_type_as_searchable = self_type.to_searchable();
        let mut candidates = Vec::new();
        for package_id in possible_packages {
            println!(
                "* searching in package {} by searchable type {}",
                package_id.display(),
                self_type_as_searchable,
            );
            let package = self
                .0
                .get(package_id)
                .with_context(|| format!("unknown package id: {package_id:?}"))?;
            if let Some(items) = package
                .methods()
                .get(&(self_type_as_searchable.clone(), ident.to_string()))
            {
                candidates.extend(items);
            };
        }

        if candidates.len() > 1 {
            // TODO: use self type and bounds to resolve correct item.
            bail!(unsupported(
                candidates[0].kind.ident(),
                "multiple impl items with the same name",
            ));
        }
        Ok(candidates.into_iter().next())
    }

    pub fn method<'a>(
        &'a self,
        self_type: &Type,
        method_name: &Ident,
    ) -> anyhow::Result<Option<&'a MethodItem>> {
        Ok(self
            .associated_item(self_type, method_name)?
            .and_then(|i| i.kind.as_method()))
    }

    pub fn trait_impls<'a>(
        &'a self,
        package_id: &PackageId,
        type_: &Type,
    ) -> anyhow::Result<impl Iterator<Item = &'a TraitImpl>> {
        let package = self
            .0
            .get(package_id)
            .with_context(|| format!("unknown package id: {package_id:?}"))?;
        Ok(package
            .trait_impls()
            .get(type_)
            .map(|v| &v[..])
            .unwrap_or(&[])
            .iter())
    }

    pub fn all_trait_impls<'a>(&'a self, type_: &Type) -> impl Iterator<Item = &'a TraitImpl> {
        self.0.values().flat_map(|package| {
            package
                .trait_impls()
                .get(type_)
                .map(|v| &v[..])
                .unwrap_or(&[])
                .iter()
        })
    }
}
