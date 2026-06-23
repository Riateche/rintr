use {
    crate::{
        definitions::ModuleDefinition,
        error::{Error, ErrorId},
        method::Method,
        namespace::TypeNamespaceItem,
        package::PackageScopes,
        package_id::PackageId,
        scope::Scope,
        scope_path::{ScopePath, ScopePathComponent},
        scope_walker::ScopeWalker,
        trait_::TraitImpl,
        type_::Type,
    },
    anyhow::{Context, bail, ensure},
    itertools::Itertools,
    proc_macro2::Span,
    std::collections::{BTreeMap, btree_map},
    syn::{Ident, spanned::Spanned},
    tracing::error,
};

#[derive(Debug)]
pub struct Scopes(BTreeMap<PackageId, PackageScopes>);

impl Scopes {
    pub fn new(package_id: PackageId) -> Self {
        let package = PackageScopes::new(package_id.clone());
        Self([(package_id, package)].into_iter().collect())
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

    pub fn add_crate(&mut self, package_id: PackageId) -> anyhow::Result<()> {
        let entry = self.0.entry(package_id.clone());
        let btree_map::Entry::Vacant(entry) = entry else {
            bail!("package {package_id:?} already exists");
        };
        entry.insert(PackageScopes::new(package_id));
        Ok(())
    }

    pub fn add_dependency(
        &mut self,
        dependant: &PackageId,
        dependency: &PackageId,
        dependency_crate_name: &str,
    ) -> anyhow::Result<()> {
        ensure!(
            self.0.contains_key(dependency),
            "unknown package id: {dependency:?}"
        );
        let scope = self
            .0
            .get_mut(dependant)
            .with_context(|| format!("unknown package id: {dependant:?}"))?;
        let entry = scope
            .dependencies_mut()
            .entry(dependency_crate_name.to_owned());
        let btree_map::Entry::Vacant(entry) = entry else {
            bail!("package {dependant:?} already has a dependency named {dependency_crate_name:?}");
        };
        entry.insert(dependency.clone());
        let ident = Ident::new(dependency_crate_name, Span::call_site());
        if let btree_map::Entry::Vacant(entry) = scope.extern_prelude_mut().entry(ident) {
            entry.insert(dependency.clone());
        } else {
            error!(
                "package {dependant:?} already has an extern prelude item {dependency_crate_name:?}"
            );
        }
        Ok(())
    }

    pub fn dependencies(
        &self,
        package_id: &PackageId,
    ) -> anyhow::Result<&BTreeMap<String, PackageId>> {
        self.0
            .get(package_id)
            .with_context(|| format!("unknown package id: {package_id:?}"))
            .map(|v| v.dependencies())
    }

    pub fn add(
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
            btree_map::Entry::Vacant(entry) => entry,
            btree_map::Entry::Occupied(entry) => {
                let ident = ident.context("attempted to create duplicate unnamed scope")?;
                let error = Error::new(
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
                return Err(error.into());
            }
        };
        entry.insert(Scope::new(
            ident,
            new_scope_path.clone(),
            (&path_component).into(),
        ));
        Ok(new_scope_path)
    }

    #[expect(dead_code)]
    pub fn module(&self, scope_path: &ScopePath) -> anyhow::Result<ModuleDefinition> {
        if let Some(parent) = scope_path.parent() {
            let parent_scope = self.get(&parent)?;
            let Some(ScopePathComponent::Module(ident)) = scope_path.last() else {
                bail!("invalid module path: last segment is not module");
            };
            let module = parent_scope
                .type_namespace
                .get(ident)
                .context("invalid module path: item not found")?;
            let TypeNamespaceItem::Module(module) = module else {
                bail!("invalid module path: not a module");
            };
            Ok(module.clone())
        } else {
            self.root_module(scope_path.package_id())
        }
    }

    pub fn root_module(&self, package_id: &PackageId) -> anyhow::Result<ModuleDefinition> {
        Ok(self
            .0
            .get(package_id)
            .context("unknown package id")?
            .root_module()
            .clone())
    }

    pub fn extern_prelude(
        &self,
        package_id: &PackageId,
    ) -> anyhow::Result<&BTreeMap<Ident, PackageId>> {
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
            && !package.dependencies().values().contains(&target_package_id)
        {
            bail!("cannot add extern prelude item referencing unreachable package");
        }
        // Overwriting existing item is permitted.
        package
            .extern_prelude_mut()
            .insert(ident, target_package_id);
        Ok(())
    }

    pub fn add_method(&mut self, package_id: &PackageId, method: Method) -> anyhow::Result<()> {
        let package = self
            .0
            .get_mut(package_id)
            .with_context(|| format!("unknown package id: {package_id:?}"))?;
        if let Some(receiver_type) = method.receiver_type() {
            let key = (receiver_type.clone(), method.name.to_string());
            match package.methods_mut().entry(key) {
                btree_map::Entry::Vacant(entry) => {
                    entry.insert(method);
                }
                btree_map::Entry::Occupied(entry) => {
                    return Err(Error::new(
                        ErrorId::DuplicateName,
                        &method.name,
                        format!("duplicate definitions with name `{}`", method.name),
                    )
                    .with_detail(
                        &entry.get().name,
                        format!("other definition for `{}`", method.name),
                    )
                    .with_detail(
                        &method.name,
                        format!("duplicate definitions for `{}`", method.name),
                    )
                    .into());
                }
            };
        } else {
            // TODO: handle methods without receiver arg
        }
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
            .entry(trait_impl.type_.clone())
            .or_default()
            .push(trait_impl);
        Ok(())
    }

    pub fn method<'a>(
        &'a self,
        package_id: &PackageId,
        receiver_type_: &Type,
        method_name: &Ident,
    ) -> anyhow::Result<Option<&'a Method>> {
        let package = self
            .0
            .get(package_id)
            .with_context(|| format!("unknown package id: {package_id:?}"))?;
        Ok(package
            .methods()
            .get(&(receiver_type_.clone(), method_name.to_string())))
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
}
