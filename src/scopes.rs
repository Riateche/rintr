use {
    crate::{
        CORE_PACKAGE_ID,
        context::InterpreterContext,
        definitions::{
            ImplItem, InherentImplItem, TraitImpl, TraitImplItemKind, TraitInstance, TraitItem,
            TraitPath,
        },
        error::{Error, ErrorId, unsupported},
        executor::{InferencePoint, infer_generic_params},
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
    proc_macro2::Span,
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

    pub fn add_impl_item(
        &mut self,
        package_id: &PackageId,
        item: InherentImplItem,
    ) -> anyhow::Result<()> {
        let package = self
            .0
            .get_mut(package_id)
            .with_context(|| format!("unknown package id: {package_id:?}"))?;
        package.add_impl_item(item)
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
        package.add_trait_impl(trait_impl)
    }

    pub fn trait_item(&self, trait_path: &TraitPath) -> anyhow::Result<&TraitItem> {
        self.get(&trait_path.parent_scope_path)?
            .type_namespace
            .get(&trait_path.ident)
            .context("invalid trait path: item not found")?
            .kind
            .as_trait()
            .context("invalid trait path: not a trait")
    }

    pub fn associated_item(
        &self,
        ctx: &InterpreterContext,
        self_type: &Type,
        ident: &Ident,
        only_methods_with_receiver: bool,
        from_scope_path: Option<&ScopePath>,
        mut diagnostics_methods: Option<&mut Vec<(Span, String)>>,
    ) -> anyhow::Result<Option<ImplItem>> {
        let receiver_owner_package = self_type.owner_package();
        let mut possible_packages = vec![receiver_owner_package];
        if receiver_owner_package == &*LANGUAGE_PRELUDE_PACKAGE_ID {
            possible_packages.push(&*CORE_PACKAGE_ID);
        }
        let self_type_as_searchable = self_type.to_searchable();
        let mut candidates = Vec::new();
        for package_id in possible_packages {
            let package = self
                .0
                .get(package_id)
                .with_context(|| format!("unknown package id: {package_id:?}"))?;
            if let Some(items) = package
                .impl_items()
                .get(&(self_type_as_searchable.clone(), ident.to_string()))
            {
                for item in items {
                    if only_methods_with_receiver {
                        if let Some(method) = item.kind.as_method() {
                            if !method.has_receiver_argument() {
                                if let Some(diagnostics_methods) = &mut diagnostics_methods {
                                    diagnostics_methods.push((
                                        method.ident().span().clone(),
                                        "this is an associated function, not a method".into(),
                                    ));
                                }
                                continue;
                            }
                            let method = method.resolved(ctx)?;
                            let receiver_arg_type =
                                method.arguments().first().context("missing receiver arg")?;
                            if !receiver_arg_type.is_equal_or_ref_to(self_type) {
                                if !method.as_function().impl_or_trait_generics().is_empty()
                                    || !method.as_function().generics().is_empty()
                                {
                                    match infer_generic_params(
                                        &[method.as_function().impl_or_trait_generics()],
                                        &[InferencePoint {
                                            expected_type: receiver_arg_type.clone(),
                                            provided_type: self_type.clone(),
                                            span: method.ident().span().clone(),
                                        }],
                                        &Span::call_site(),
                                        false,
                                    ) {
                                        Ok(mapping) => {
                                            match method.instantiate_impl(
                                                &mapping,
                                                ctx,
                                                &Span::call_site(),
                                            ) {
                                                Ok(method) => {
                                                    let receiver_arg_type = method
                                                        .arguments()
                                                        .first()
                                                        .context("missing receiver arg")?;
                                                    if !receiver_arg_type
                                                        .is_equal_or_ref_to(self_type)
                                                    {
                                                        if let Some(diagnostics_methods) =
                                                            &mut diagnostics_methods
                                                        {
                                                            diagnostics_methods.push((
                                                                method.ident().span().clone(),
                                                                format!("this method can be called on a value of type `{}`, not `{}`",
                                                                    receiver_arg_type, self_type,
                                                                )
                                                            ));
                                                        }
                                                        continue;
                                                    }
                                                    candidates
                                                        .push(ImplItem::InstantiatedMethod(method));
                                                    continue;
                                                }
                                                Err(err) => {
                                                    let err_message = if let Some(err) =
                                                        err.downcast_ref::<Error>()
                                                    {
                                                        err.message().to_owned()
                                                    } else {
                                                        err.to_string()
                                                    };
                                                    if let Some(diagnostics_methods) =
                                                        &mut diagnostics_methods
                                                    {
                                                        diagnostics_methods.push((
                                                            method.ident().span().clone(),
                                                            format!(
                                                                "this method is unavailable: {err_message}",
                                                            ),
                                                        ));
                                                    }
                                                    continue;
                                                }
                                            }
                                        }
                                        Err(_err) => {
                                            if let Some(diagnostics_methods) =
                                                &mut diagnostics_methods
                                            {
                                                diagnostics_methods.push((
                                                    method.ident().span().clone(),
                                                    format!("this method can be called on a value of type `{}`, not `{}` (cannot infer type)",
                                                        receiver_arg_type, self_type,
                                                    )
                                                ));
                                            }
                                            continue;
                                        }
                                    }
                                }
                            }
                        } else {
                            if let Some(diagnostics_methods) = &mut diagnostics_methods {
                                diagnostics_methods.push((
                                    item.kind.ident().span().clone(),
                                    "this is not a method".into(),
                                ));
                            }
                            continue;
                        }
                    }

                    candidates.push(ImplItem::Inherent(item.clone()));
                }
            };
        }

        // If there is an available inherent impl item, trait impls are never resolved
        // (even if they are in scope).
        if candidates.is_empty() {
            for package in self.0.values() {
                let items = package
                    .trait_impls()
                    .get(&self_type_as_searchable)
                    .into_iter()
                    .flatten()
                    .flat_map(|impl_| impl_.item(ident))
                    .filter(|item| {
                        if only_methods_with_receiver {
                            matches!(
                                item.kind,
                                TraitImplItemKind::Method {
                                    has_receiver_argument: true
                                }
                            )
                        } else {
                            true
                        }
                    });
                for item in items {
                    if only_methods_with_receiver {
                        match &item.kind {
                            TraitImplItemKind::Method {
                                has_receiver_argument,
                            } => {
                                if !has_receiver_argument {
                                    if let Some(diagnostics_methods) = &mut diagnostics_methods {
                                        diagnostics_methods.push((
                                            item.ident.span().clone(),
                                            "this is an associated function, not a method".into(),
                                        ));
                                    }
                                    continue;
                                }
                            }
                            TraitImplItemKind::Const => {
                                if let Some(diagnostics_methods) = &mut diagnostics_methods {
                                    diagnostics_methods.push((
                                        item.ident.span().clone(),
                                        "this is not a method".into(),
                                    ));
                                }
                                continue;
                            }
                        }
                    }
                    if let Some(from_scope_path) = from_scope_path {
                        if !item
                            .trait_impl
                            .trait_instance()
                            .trait_
                            .is_in_scope(ctx, from_scope_path)?
                        {
                            if let Some(diagnostics_methods) = &mut diagnostics_methods {
                                diagnostics_methods.push((
                                    item.ident.span().clone(),
                                    format!(
                                        "unavailable because trait `{}` is not in scope",
                                        item.trait_impl.trait_instance().trait_.ident()
                                    ),
                                ));
                            }
                            continue;
                        }
                    }
                    candidates.push(ImplItem::Trait(item));
                }
            }
        }

        if candidates.len() > 1 {
            // TODO: use self type and bounds to resolve correct item.
            let mut error = unsupported(ident, "multiple impl items with the same name");
            for candidate in candidates {
                error = error.with_detail(candidate.ident(), "possible item here".into());
            }
            bail!(error);
        }
        Ok(candidates.into_iter().next())
    }

    pub fn trait_impl(
        &self,
        type_: &Type,
        trait_: &TraitInstance,
    ) -> anyhow::Result<Option<&TraitImpl>> {
        let mut package_ids = vec![type_.owner_package()];
        let trait_package_id = trait_.trait_.trait_path().parent_scope_path.package_id();
        if type_.owner_package() != trait_package_id {
            package_ids.push(trait_package_id);
        }
        for package_id in package_ids {
            let package = self
                .0
                .get(package_id)
                .with_context(|| format!("unknown package id: {package_id:?}"))?;
            if let Some(r) = package
                .trait_impls()
                .get(&type_.to_searchable())
                .into_iter()
                .flatten()
                .find(|impl_| impl_.trait_instance() == trait_ && impl_.self_type() == type_)
            {
                return Ok(Some(r));
            }
        }
        Ok(None)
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
