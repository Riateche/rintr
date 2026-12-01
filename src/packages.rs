use {
    crate::{
        ALLOC_PACKAGE_ID, CORE_PACKAGE_ID, STD_PACKAGE_ID, bail,
        definitions::{
            Bound, Bounds, ConstParameter, ConstParameterValue, EnumItem, ImplItem,
            ImplItemDefinition, ImplRef, InherentImpl, Knowns, MethodDefinition, ParamMapping,
            Parameter, ParameterValue, Parameters, ResolvedTraitImpl, StructItem,
            SubstitutionContext, TraitImpl, TraitImplItem, TraitInstance, TraitItem, TraitItemItem,
            TraitItemItemKind, TraitPath, UnionItem, dyn_trait_impls,
        },
        ensure,
        error::{Context, Error, ErrorDetail, ErrorId, ErrorLevel, Result, WithErrSpan},
        execution::{Memory, StackConfig},
        global_caches::{GlobalCaches, TraitImplInstantiation, TraitImplQuery, TraitRequestKey},
        infer::TraitPredicate,
        namespace::{NamespaceKind, TypeNamespaceItemKind},
        package::{Package, PackageCaches},
        package_config::PackageDependencyConfig,
        package_id::{LANGUAGE_PRELUDE_PACKAGE_ID, PackageId},
        scope::{Scope, UnnamedScopeId, UnnamedScopeKind},
        scope_path::{ScopePath, ScopePathComponent},
        scope_walker::ScopeWalker,
        scoped,
        type_::{ClosureType, Type, TypeKey, TypeParameter, UnresolvedAssociatedType},
        type_check::{
            UnknownFactory, const_substitutions, insert_unknowns_mapping, type_substitutions,
        },
        vtable::{VtableLayout, vtable_layout},
        well_known::WELL_KNOWN,
    },
    derive_more::From,
    indexmap::IndexMap,
    std::{
        collections::{BTreeMap, HashSet, VecDeque},
        fmt::Display,
        sync::Arc,
    },
    syn::{Ident, spanned::Spanned},
};

#[derive(Debug, Default)]
pub struct Packages(IndexMap<PackageId, Arc<Package>>);

#[derive(Debug, Clone, From)]
enum AssociatedItem {
    Impl(ImplItem),
    /// An item of a trait, as the trait declares it, for a `self_type` that implements the
    /// trait without one impl being known to provide it: a bound proves it, or several
    /// overlapping impls fit and which one runs is decided later.
    Trait {
        self_type: Type,
        trait_: TraitInstance,
        item: TraitItemItem,
    },
}

impl AssociatedItem {
    fn namespace(&self) -> NamespaceKind {
        match self {
            AssociatedItem::Impl(item) => item.namespace(),
            AssociatedItem::Trait { item, .. } => item.kind.namespace(),
        }
    }

    fn resolved(
        &self,
        context: Definitions<'_>,
        knowns: &Knowns,
        error_level: ErrorLevel,
    ) -> Result<ImplItemDefinition> {
        match self {
            AssociatedItem::Impl(item) => item.resolved(context, error_level),
            AssociatedItem::Trait {
                self_type,
                trait_,
                item,
            } => {
                // A bare parameter is proven to implement the trait by a bound, never by an
                // impl: only a blanket impl can match it, and matching one would commit the
                // call to that impl's items even though the parameter may be instantiated
                // with a type the blanket impl does not cover. The trait's own declaration
                // is what the call binds to, and `trait_default_to_concrete` swaps in the
                // impl's item once the parameter is substituted.
                //
                // `Minimal`: a missing impl is the expected answer for the remaining types
                // that still carry parameters.
                if !self_type.is_parameter()
                    && let Ok(Some(impl_)) = context.find_trait_impl(
                        self_type,
                        TraitRequest::Instance(trait_),
                        knowns,
                        ErrorLevel::Minimal,
                    )
                    && let Ok(item) = impl_.item(&item.ident)
                {
                    return Ok(item.clone());
                }
                let trait_definition = trait_.definition(context, knowns, error_level)?;
                trait_definition.item(&item.ident).cloned()
            }
        }
    }

    #[expect(dead_code)]
    fn impl_generics(&self) -> &[Parameter] {
        match self {
            AssociatedItem::Impl(item) => item.impl_params(),
            AssociatedItem::Trait { trait_, .. } => trait_.trait_().all_params(),
        }
    }
}

impl Packages {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn scope(&self, path: &ScopePath) -> Result<&Scope> {
        let mut scope = self
            .0
            .get(path.package_id())
            .with_context(ErrorLevel::Detailed, || {
                format!("unknown package id: {:?}", path.package_id())
            })?
            .root_scope();
        for item in path.components() {
            scope = scope
                .child_scopes
                .get(item)
                .with_context(ErrorLevel::Detailed, || {
                    format!("scope {} not found in {}", item, scope.path)
                })?;
        }
        Ok(scope)
    }

    pub fn scope_mut(&mut self, path: &ScopePath) -> Result<&mut Scope> {
        let mut scope = self.package_mut(path.package_id())?.root_scope_mut();
        for item in path.components() {
            scope = scope
                .child_scopes
                .get_mut(item)
                .with_context(ErrorLevel::Detailed, || {
                    format!("scope {} not found in {}", item, scope.path)
                })?;
        }
        Ok(scope)
    }

    pub fn walker(&self, start_path: ScopePath) -> ScopeWalker<'_> {
        ScopeWalker::new(self, start_path)
    }

    pub fn package_as_dependency_config(
        &self,
        package_id: &PackageId,
    ) -> Result<PackageDependencyConfig> {
        let digest = self
            .0
            .get(package_id)
            .with_context(ErrorLevel::Detailed, || {
                format!("unknown package id: {package_id:?}")
            })?
            .input_digest();
        Ok(PackageDependencyConfig {
            package_id: package_id.clone(),
            digest,
        })
    }

    pub fn add_package(&mut self, package: Arc<Package>) -> Result<()> {
        let entry = self.0.entry(package.id().clone());
        let indexmap::map::Entry::Vacant(entry) = entry else {
            bail!(
                ErrorLevel::Detailed,
                "package {:?} already exists",
                package.id()
            );
        };
        entry.insert(package);
        Ok(())
    }

    /// The packages that `base` and `roots` can reach: themselves and all of their
    /// dependencies, transitively, in breadth-first order.
    ///
    /// Code in a package can only name items of its dependency closure, so this view answers
    /// every question an execution or a load of `roots` can ask -- and it costs as much as the
    /// closure, not as much as everything else that happens to be loaded.
    pub fn view<'a>(
        &self,
        base: impl IntoIterator<Item = &'a PackageId>,
        roots: impl IntoIterator<Item = &'a PackageId>,
    ) -> Result<Packages> {
        let mut view = Packages::new();
        let mut pending: VecDeque<&PackageId> = base.into_iter().chain(roots).collect();
        while let Some(package_id) = pending.pop_front() {
            if view.0.contains_key(package_id) {
                continue;
            }
            let package = self
                .0
                .get(package_id)
                .with_context(ErrorLevel::Detailed, || {
                    format!("unknown package id: {package_id:?}")
                })?;
            pending.extend(
                package
                    .dependencies()
                    .values()
                    .map(|dependency| &dependency.package_id),
            );
            view.0.insert(package_id.clone(), Arc::clone(package));
        }
        Ok(view)
    }

    /// Remove a package and return it, regardless of whether anything depends on it.
    pub fn take_package(&mut self, package_id: &PackageId) -> Result<Arc<Package>> {
        self.0
            .shift_remove(package_id)
            .with_context(ErrorLevel::Detailed, || {
                format!("unknown package id: {package_id:?}")
            })
    }

    pub fn ids(&self) -> impl Iterator<Item = &PackageId> {
        self.0.keys()
    }

    pub fn has_package(&self, package_id: &PackageId) -> bool {
        self.0.contains_key(package_id)
    }

    pub fn package(&self, package_id: &PackageId) -> Result<&Package> {
        self.shared_package(package_id).map(|package| &**package)
    }

    pub fn shared_package(&self, package_id: &PackageId) -> Result<&Arc<Package>> {
        self.0
            .get(package_id)
            .with_context(ErrorLevel::Detailed, || {
                format!("unknown package id: {package_id:?}")
            })
    }

    /// The package with `package_id`, for modification.
    ///
    /// Only a package that is not shared can be modified: the one being loaded, or one that
    /// was taken out of the registry while nothing else holds it. A published package is
    /// read concurrently by any number of executions.
    pub fn package_mut(&mut self, package_id: &PackageId) -> Result<&mut Package> {
        let package = self
            .0
            .get_mut(package_id)
            .with_context(ErrorLevel::Detailed, || {
                format!("unknown package id: {package_id:?}")
            })?;
        Arc::get_mut(package).with_context(ErrorLevel::Detailed, || {
            format!(
                "package {} is shared and cannot be modified",
                package_id.display()
            )
        })
    }

    pub fn remove_package(&mut self, package_id: &PackageId) -> Result<()> {
        if !self.has_package(package_id) {
            bail!(
                ErrorLevel::Detailed,
                "package not found: {}",
                package_id.display()
            );
        }
        if self.0.values().any(|p| p.depends_on(package_id)) {
            bail!(
                ErrorLevel::Detailed,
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
    ) -> Result<()> {
        let dependency_config = self.package_as_dependency_config(dependency)?;
        let package = self.package_mut(dependant)?;
        package.add_dependency(dependency_crate_name, dependency_config)?;
        Ok(())
    }

    pub fn dependencies(
        &self,
        package_id: &PackageId,
    ) -> Result<&BTreeMap<String, PackageDependencyConfig>> {
        self.0
            .get(package_id)
            .with_context(ErrorLevel::Detailed, || {
                format!("unknown package id: {package_id:?}")
            })
            .map(|v| v.dependencies())
    }

    /// Create a scope that has no name of its own, under `parent_scope_path`.
    ///
    /// The id comes from the parent's current child count, so creating the scope and naming
    /// it are one step and no caller can name one itself.
    pub fn add_unnamed_scope(
        &mut self,
        parent_scope_path: &ScopePath,
        kind: UnnamedScopeKind,
    ) -> Result<ScopePath> {
        let id = UnnamedScopeId::next_in(self.scope(parent_scope_path)?);
        self.add_scope(parent_scope_path, ScopePathComponent::unnamed(kind, id))
    }

    pub fn add_scope(
        &mut self,
        parent_scope_path: &ScopePath,
        path_component: ScopePathComponent,
    ) -> Result<ScopePath> {
        let ident = match &path_component {
            ScopePathComponent::Module(ident)
            | ScopePathComponent::Type(ident)
            | ScopePathComponent::Function(ident)
            | ScopePathComponent::Trait(ident) => Some(ident.clone()),
            ScopePathComponent::Impl(_)
            | ScopePathComponent::Closure(_)
            | ScopePathComponent::MatchArm { .. }
            | ScopePathComponent::ForLoop(_)
            | ScopePathComponent::IfThen(_)
            | ScopePathComponent::WhileLoop(_)
            | ScopePathComponent::Block(_) => None,
        };
        let new_scope_path = parent_scope_path.join(path_component.clone());
        let entry = self
            .scope_mut(parent_scope_path)?
            .child_scopes
            .entry(path_component.clone());
        let entry = match entry {
            indexmap::map::Entry::Vacant(entry) => entry,
            indexmap::map::Entry::Occupied(entry) => {
                // An unnamed scope is named by its position among its parent's children,
                // which cannot repeat, so reaching this without an ident is a bug here.
                let ident = ident.context(
                    ErrorLevel::Detailed,
                    "attempted to create duplicate unnamed scope",
                )?;
                // The component's own ident is the redefinition site.
                let error = Error::new_without_snippet(
                    ErrorId::DuplicateName,
                    &ident,
                    format!("the name `{}` is defined multiple times", ident),
                    ErrorLevel::Detailed,
                );
                let error = if let Some(previous) = &entry.get().ident {
                    error
                        .with_detail(
                            previous,
                            format!("previous definition of `{}` here", previous),
                        )
                        .with_detail(&ident, format!("`{}` redefined here", ident))
                } else {
                    error.with_detail(&ident, format!("`{}` redefined here", ident))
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

    pub fn extern_prelude(&self, package_id: &PackageId) -> Result<&IndexMap<Ident, PackageId>> {
        self.0
            .get(package_id)
            .with_context(ErrorLevel::Detailed, || {
                format!("unknown package id: {package_id:?}")
            })
            .map(|v| v.extern_prelude())
    }

    pub fn add_extern_prelude_item(
        &mut self,
        package_id: &PackageId,
        ident: Ident,
        target_package_id: PackageId,
    ) -> Result<()> {
        let package = self.package_mut(package_id)?;
        if package_id != &target_package_id
            && !package
                .dependencies()
                .values()
                .any(|d| d.package_id == target_package_id)
        {
            bail!(
                ErrorLevel::Detailed,
                "cannot add extern prelude item referencing unreachable package"
            );
        }
        // Overwriting existing item is permitted.
        package
            .extern_prelude_mut()
            .insert(ident, target_package_id);
        Ok(())
    }

    pub fn add_impl(&mut self, package_id: &PackageId, item: InherentImpl) -> Result<()> {
        let package = self.package_mut(package_id)?;
        package.add_impl(item)
    }

    pub fn add_trait_impl(&mut self, package_id: &PackageId, trait_impl: TraitImpl) -> Result<()> {
        let package = self.package_mut(package_id)?;
        package.add_trait_impl(trait_impl)
    }

    pub fn add_pending_impl_block(
        &mut self,
        package_id: &PackageId,
        impl_block: scoped::ImplBlock,
    ) -> Result<()> {
        self.package_mut(package_id)?
            .add_pending_impl_block(impl_block);
        Ok(())
    }

    pub fn take_pending_impl_blocks(
        &mut self,
        package_id: &PackageId,
    ) -> Result<Vec<scoped::ImplBlock>> {
        Ok(self.package_mut(package_id)?.take_pending_impl_blocks())
    }

    /// Park the body of one anonymous const, built by scope initialization.
    pub fn add_const_arg_body(
        &mut self,
        scope_path: ScopePath,
        expr: Arc<syn::Expr>,
        body: Arc<scoped::Expr>,
    ) -> Result<()> {
        let package_id = scope_path.package_id().clone();
        self.package_mut(&package_id)?
            .add_const_arg_body(scope_path, expr, body);
        Ok(())
    }

    pub fn add_failed_impl(
        &mut self,
        package_id: &PackageId,
        impl_: Arc<syn::ItemImpl>,
        error: Error,
    ) -> Result<()> {
        let package = self.package_mut(package_id)?;
        package.add_failed_impl(impl_, error);
        Ok(())
    }

    pub fn trait_item(&self, trait_path: &TraitPath) -> Result<&TraitItem> {
        self.scope(&trait_path.parent_scope_path)?
            .type_namespace
            .get(&trait_path.ident)
            .context(ErrorLevel::Detailed, "invalid trait path: item not found")?
            .kind
            .as_trait()
            .context(ErrorLevel::Detailed, "invalid trait path: not a trait")
    }

    /// `query.ident` as `trait_instance` declares it, with `Self` = `query.self_type`.
    ///
    /// For a self type that several impls of the trait fit while it is still generic --
    /// `impl<T: Clone> CopySpec for T` and its specialization `impl<T: TrivialClone>` both
    /// fit `T`. Which one runs can only be decided once `T` is known, and instantiation does
    /// that from the declaration this returns.
    fn trait_declared_item(
        &self,
        query: &mut AssociatedItemQuery<'_>,
        trait_instance: &TraitInstance,
    ) -> Result<ImplItemDefinition> {
        let item = trait_instance.trait_().item(query.ident)?.clone();
        self.check_associated_item(
            query,
            AssociatedItem::Trait {
                self_type: query.self_type.clone(),
                trait_: trait_instance.clone(),
                item,
            },
        )
    }

    fn check_associated_item(
        &self,
        query: &mut AssociatedItemQuery<'_>,
        item: AssociatedItem,
    ) -> Result<ImplItemDefinition> {
        if let AssociatedItem::Impl(ImplItem::Inherent(item)) = &item {
            match item.visibility() {
                Ok(visibility) => {
                    if !visibility.is_visible_in(query.from_scope_path) {
                        bail!(Error::new(
                            ErrorId::PrivateItem,
                            query.ident.span(),
                            format!("{} is private", item.description_for_error()),
                            "private item",
                            query.error_level,
                        ));
                    }
                }
                Err(err) => return Err(err.clone()),
            }
        }

        if let Some(namespace) = query.namespace {
            if namespace != item.namespace() {
                match namespace {
                    NamespaceKind::Type => bail!(ErrorLevel::Detailed, "this is not a type"),
                    NamespaceKind::Value => bail!(ErrorLevel::Detailed, "this is not a value"),
                    NamespaceKind::Macro => bail!(ErrorLevel::Detailed, "this is not a macro"),
                };
            }
        }

        let resolved_item = item
            .resolved(query.ctx, query.knowns, query.error_level)
            .or_err_span(query.ident.span())?;
        if query.only_methods_with_receiver {
            if let ImplItemDefinition::Method(method) = &resolved_item {
                ensure!(
                    method.has_receiver_argument(),
                    ErrorLevel::Detailed,
                    "this is an associated function, not a method"
                );
            } else {
                bail!(ErrorLevel::Detailed, "this is not a method");
            }
        }

        let item_self_or_receiver_type = if query.only_methods_with_receiver {
            resolved_item
                .as_method()
                .context(ErrorLevel::Detailed, "this is not a method")?
                .arguments()
                .first()
                .context(ErrorLevel::Detailed, "missing receiver arg")?
                .clone()
        } else {
            match &resolved_item {
                ImplItemDefinition::Method(definition) => definition.self_type().clone(),
                ImplItemDefinition::Const(definition) => definition
                    .self_type()
                    .cloned()
                    .context(ErrorLevel::Detailed, "missing self type for impl const")?,
                ImplItemDefinition::Type(definition) => definition.self_type().clone(),
            }
        };

        if &item_self_or_receiver_type == query.self_type {
            return Ok(resolved_item);
        }

        if let Type::Parameter(_) = &item_self_or_receiver_type
            && (query.self_type.is_parameter() || query.self_type.is_associated_type())
        {
            let mut mapping = ParamMapping::new();
            mapping
                .insert_type_mapping(item_self_or_receiver_type.clone(), query.self_type.clone());
            let m = resolved_item
                .substitute_params(SubstitutionContext::new(
                    query.ctx,
                    &mapping,
                    query.knowns,
                    query.error_level,
                ))
                .or_err_span(resolved_item.ident().span())?;
            return Ok(m);
        }

        // Substitution is not supported for Type items yet.
        if query.unknown_factory.is_some() {
            // Item's self/receiver type doesn't match exactly, but we'll try to find a substitution
            // to bring them to equality.

            // Insert unknowns in the item types. For example,
            // `S<T>` becomes `S<_unknown1_>`.
            // Note: we don't need to handle the method's own generic params here
            // because the method's self/receiver type cannot depend on them.
            let item_to_unknowns = insert_unknowns_mapping(
                resolved_item.impl_or_trait_params()?,
                &[],
                query.unknown_factory.as_deref_mut().unwrap(),
            );

            let item_self_or_receiver_type_with_unknowns = item_self_or_receiver_type
                .substitute_params(SubstitutionContext::new(
                    query.ctx,
                    &item_to_unknowns,
                    query.knowns,
                    query.error_level,
                ))
                .or_err_span(resolved_item.ident().span())?;

            // Insert unknowns in requested self/receiver type.
            let self_to_unknowns = match query.self_type {
                Type::Struct(self_type) => insert_unknowns_mapping(
                    self_type
                        .struct_definition(query.ctx, query.knowns, query.error_level)
                        .or_err_span(query.ident.span())?
                        .params(),
                    &[],
                    query.unknown_factory.as_deref_mut().unwrap(),
                ),
                Type::Enum(self_type) => insert_unknowns_mapping(
                    self_type
                        .enum_definition(query.ctx, query.knowns, query.error_level)
                        .or_err_span(query.ident.span())?
                        .params(),
                    &[],
                    query.unknown_factory.as_deref_mut().unwrap(),
                ),
                Type::Union(self_type) => insert_unknowns_mapping(
                    self_type
                        .union_definition(query.ctx, query.knowns, query.error_level)
                        .or_err_span(query.ident.span())?
                        .params(),
                    &[],
                    query.unknown_factory.as_deref_mut().unwrap(),
                ),
                _ => ParamMapping::new(),
            };
            let self_with_unknowns = query
                .self_type
                .substitute_params(SubstitutionContext::new(
                    query.ctx,
                    &self_to_unknowns,
                    query.knowns,
                    query.error_level,
                ))
                .or_err_span(resolved_item.ident().span())?;
            if type_substitutions(&item_self_or_receiver_type, &self_with_unknowns).is_some() {
                // Item's self/receiver type is more narrow than requested.
                // Example: requested method on `S<T>`, found method on `S<bool>`.
                // In this case, we return found item as-is, so that the narrower type can
                // drive type inference at call site.
                return Ok(resolved_item);
            }

            if let Some(mapping) =
                type_substitutions(query.self_type, &item_self_or_receiver_type_with_unknowns)
            {
                // Requested self/receiver type is more narrow than on the found item.
                // Example: requested method on `S<bool>`, found method on `S<T>`.
                // In this case, we substitute params in the item to match the requested type.

                // `mapping` uses unknowns, so before we apply it to the item,
                // we need to apply unknown mapping to the item.
                return resolved_item
                    .substitute_params(SubstitutionContext::new(
                        query.ctx,
                        &item_to_unknowns,
                        query.knowns,
                        query.error_level,
                    ))
                    .or_err_span(resolved_item.ident().span())?
                    .substitute_params(SubstitutionContext::new(
                        query.ctx,
                        &mapping,
                        query.knowns,
                        query.error_level,
                    ))
                    .or_err_span(resolved_item.ident().span());
            }
        }

        if resolved_item.is_method() && query.only_methods_with_receiver {
            bail!(
                ErrorLevel::Detailed,
                "this method can be called on a value of type `{}`, not `{}`",
                item_self_or_receiver_type,
                query.self_type
            );
        } else {
            bail!(
                ErrorLevel::Detailed,
                "this item is only available on type `{}`, not `{}`",
                item_self_or_receiver_type,
                query.self_type
            );
        }
    }

    fn associated_item(&self, query: &mut AssociatedItemQuery<'_>) -> Result<ImplItemDefinition> {
        let receiver_owner_package = query.self_type.owner_package();
        let mut possible_packages = vec![receiver_owner_package];
        // A primitive type belongs to no package of its own, and its inherent impls are
        // spread over the ones the compiler lets write them: `[T]::len` is in `core`,
        // `[T]::to_vec` in `alloc`. A pointer is in the same position.
        if receiver_owner_package == &*LANGUAGE_PRELUDE_PACKAGE_ID || query.self_type.is_pointer() {
            possible_packages.extend(
                [&*CORE_PACKAGE_ID, &*ALLOC_PACKAGE_ID, &*STD_PACKAGE_ID]
                    .into_iter()
                    .filter(|id| *id != receiver_owner_package && self.0.contains_key(*id)),
            );
        }
        let self_key = TypeKey::of(query.self_type);
        let mut candidates = Vec::new();
        let mut error_details = Vec::new();
        let mut keys_to_search = self_key.lookup_keys();
        if query.only_methods_with_receiver
            && let Some(referent) = self_key.referent()
        {
            keys_to_search.extend(referent.lookup_keys());
        }
        if query.only_trait_items {
            possible_packages.clear();
        }
        for package_id in possible_packages {
            let package = self.0.get(package_id).with_context(query.error_level, || {
                format!("unknown package id: {package_id:?}")
            })?;
            let items = keys_to_search
                .iter()
                .flat_map(|key| package.impls().get(&(key.clone(), query.ident.to_string())))
                .flatten()
                .flat_map(|impl_| impl_.item(query.ident));

            for item in items {
                match self.check_associated_item(query, ImplItem::Inherent(item.clone()).into()) {
                    Ok(item) => {
                        candidates.push(item);
                    }
                    Err(err) => {
                        push_error_detail(
                            &mut error_details,
                            &err,
                            query.error_level,
                            &format!("{} is unavailable", item.description_for_error()),
                            item.ident(),
                        );
                    }
                }
            }
        }
        #[allow(clippy::mutable_key_type)]
        let mut found_trait_impls = HashSet::new();

        // If there is an available inherent impl item, trait impls are never resolved
        // (even if they are in scope). If no inherent impl items are found, we proceed to
        // trait impl search.
        let ident = query.ident.clone();
        if candidates.is_empty() {
            // Types that can lead to a matching method if they implement some trait.
            // We always look for traits `self_type` implements. When `self_type`
            // is a reference (`&T` or `&mut T`), we also look for traits `T` implements.
            // If any such implementation has a method that takes `&self` or `&mut self`,
            // that method's receiver type would match `self_type`.
            let mut possible_trait_implementors = vec![query.self_type.clone()];
            if query.only_methods_with_receiver
                && let Type::Ref(reference) = query.self_type
            {
                possible_trait_implementors.push(reference.target().clone());
            }
            let knowns = query.knowns;
            // What each candidate is known to implement, and -- for a trait object -- the
            // vtable layout that says which of those methods it can actually dispatch.
            //
            // A trait object has to be listed here rather than left to the impl search
            // below: there is no `impl Tr for dyn Tr` in any package, because carrying an
            // implementation is what the vtable itself does.
            let mut implementors = Vec::<(Type, TraitInstance, Option<Arc<VtableLayout>>)>::new();
            for type_ in &possible_trait_implementors {
                for trait_ in knowns.trait_impls(type_) {
                    implementors.push((type_.clone(), trait_, None));
                }
                if let Type::Dyn(dyn_) = type_ {
                    let layout = vtable_layout(dyn_, query.ctx, knowns, query.error_level)?;
                    for trait_ in dyn_trait_impls(dyn_, query.ctx, knowns, query.error_level)? {
                        implementors.push((type_.clone(), trait_, Some(layout.clone())));
                    }
                }
            }
            let items = implementors
                .into_iter()
                .flat_map(|(self_type, trait_, layout)| {
                    trait_
                        .trait_()
                        .items()
                        .iter()
                        .find(|item| item.ident == ident)
                        // A method the vtable has no slot for is unreachable through a trait
                        // object, which is what `where Self: Sized` on a trait method asks for.
                        .filter(|item| match (&layout, &item.kind) {
                            (Some(layout), TraitItemItemKind::Method { .. }) => layout
                                .slot(trait_.trait_().trait_path(), &item.ident)
                                .is_some(),
                            _ => true,
                        })
                        .map(|item| (self_type, trait_.clone(), item.clone()))
                });

            for (self_type, trait_, item) in items {
                if found_trait_impls.contains(&trait_) {
                    continue;
                }
                if let Some(required) = query.trait_
                    && !required.matches(&trait_)
                {
                    continue;
                }
                // A self type with a shape of its own is proven to implement the trait by its
                // impls, which is also how the trait's arguments get chosen, so they are left
                // open for the call to settle. The bound that names it is usually the trait
                // impl's own assumption about `Self`, and taking its arguments as given would
                // bind every call to that one instance: inside
                // `impl<I> SpecExtend<&T, I> for Vec<T>`, `self.spec_extend(iter.cloned())` is
                // a call of `SpecExtend<_, Cloned<I>>`, not of `SpecExtend<&T, I>`.
                let trait_with_unknowns = if !self_type.is_parameter()
                    && !self_type.is_associated_type()
                    && !self_type.is_inference_variable()
                    && !self_type.is_dyn()
                    && !trait_.params().is_empty()
                    && query.trait_.is_none()
                    && let Some(unknown_factory) = query.unknown_factory.as_deref_mut()
                {
                    let trait_item = trait_.trait_().clone();
                    let params = trait_item
                        .explicit_params()
                        .iter()
                        .map(|param| param.unknown_value(unknown_factory))
                        .collect();
                    TraitInstance::new(trait_item, params)
                } else {
                    trait_.clone()
                };
                match self.check_associated_item(
                    query,
                    AssociatedItem::Trait {
                        self_type,
                        trait_: trait_with_unknowns,
                        item: item.clone(),
                    },
                ) {
                    Ok(found_item) => {
                        // Only a candidate that matched claims the trait instance. A bound
                        // proves the trait holds, but the item it offers is the trait's own
                        // declaration -- when that doesn't fit, the `impl` below is the one
                        // that does, and it must not be deduplicated away.
                        found_trait_impls.insert(trait_.clone());
                        candidates.push(found_item);
                    }
                    Err(err) => {
                        push_error_detail(
                            &mut error_details,
                            &err,
                            query.error_level,
                            &format!(
                                "{} from {} is unavailable",
                                item.description_for_error(),
                                trait_.description_for_error(),
                            ),
                            &item.ident,
                        );
                    }
                }
            }
        }

        if candidates.is_empty() {
            // The same key expansion the inherent search uses: an impl for `[T]` is
            // registered under the key its parameter erases to, not under `[u8]`.
            //
            // Only the first impl of a trait that turns up is considered, so the keys are
            // ordered by how much they erase: the receiver's own keys and the referent's
            // are interleaved, which puts `[T]`'s `ToOwned` ahead of the blanket
            // `impl<T: Clone> ToOwned for T` and `i32`'s `Clone` ahead of
            // `impl<T: Clone> Clone for &T`.
            let self_keys = self_key.lookup_keys();
            let referent_keys = match self_key.referent() {
                Some(referent) if query.only_methods_with_receiver => referent.lookup_keys(),
                _ => Vec::new(),
            };
            let mut keys_to_search = Vec::with_capacity(self_keys.len() + referent_keys.len());
            for index in 0..self_keys.len().max(referent_keys.len()) {
                keys_to_search.extend(self_keys.get(index).cloned());
                keys_to_search.extend(referent_keys.get(index).cloned());
            }
            keys_to_search.dedup();
            // Blanket impls are registered under `Any`.
            if !keys_to_search.contains(&TypeKey::Any) {
                keys_to_search.push(TypeKey::Any);
            }

            // Grouped by trait, because one trait can offer the name from several of its
            // impls: `From<u32> for S`, `From<bool> for S` and `core`'s blanket
            // `From<T> for T` all have a `from`.
            //
            // Each group also records the self type its impls were found for: the receiver,
            // or -- under a key only the referent produced -- what the receiver refers to.
            #[allow(clippy::mutable_key_type)]
            let mut by_trait = IndexMap::<TraitPath, (Type, Vec<TraitImplItem>)>::new();
            // The key is the outer loop: which impl of a trait is reached first has to be
            // decided by how well its self type fits, not by the order of the packages.
            //
            // Deduplicated per shape of the self type, though: two impls of one trait instance
            // for the same shape overlap, and which of them runs -- specialization, or a
            // conflict -- is decided once the self type is known, from the trait's declaration.
            let mut found_impls = HashSet::new();
            for key in &keys_to_search {
                let items = self
                    .0
                    .values()
                    .flat_map(|package| package.trait_impls().get(key))
                    .flatten()
                    .flat_map(|impl_| impl_.item(query.ident));
                for item in items {
                    let trait_instance = item.trait_impl().trait_instance();
                    if found_trait_impls.contains(trait_instance)
                        || found_impls.iter().any(|(found_key, found_instance)| {
                            found_instance == trait_instance && found_key != key
                        })
                    {
                        continue;
                    }
                    found_impls.insert((key.clone(), trait_instance.clone()));
                    let self_type = if let Some(reference) = query.self_type.as_ref_type()
                        && referent_keys.contains(key)
                        && !self_keys.contains(key)
                    {
                        reference.target()
                    } else {
                        query.self_type
                    };
                    let (_self_type, items) = by_trait
                        .entry(
                            item.trait_impl()
                                .trait_instance()
                                .trait_()
                                .trait_path()
                                .clone(),
                        )
                        .or_insert_with(|| (self_type.clone(), Vec::new()));
                    items.push(item);
                }
            }
            for (group_self_type, group) in by_trait.into_values() {
                let trait_instance = group[0].trait_impl().trait_instance();
                let associated_item = match &group[..] {
                    [item] => ImplItem::Trait(item.clone()).into(),
                    // Which impl of the trait runs is decided by the arguments at the call site,
                    // and they are not a part of this lookup: `S::from(5u32)` names
                    // the trait's input type nowhere. So the name resolves to the trait's
                    // own declaration with the trait's parameters left open -- the same
                    // thing `From::from(5u32)` resolves to, only with `Self` already known
                    // -- and inference picks the impl from there. Several impls for one
                    // shape -- `Box<T, A>`, `Box<str>` and `Box<[T], A>` all implement
                    // `Clone` -- end up here too, and are told apart once `Self` is known.
                    _ => {
                        if let Some(unknown_factory) = query.unknown_factory.as_deref_mut() {
                            let trait_item = trait_instance.trait_().clone();
                            let declaration = trait_item.item(query.ident)?.clone();
                            let params = trait_item
                                .explicit_params()
                                .iter()
                                .map(|param| param.unknown_value(unknown_factory))
                                .collect();
                            AssociatedItem::Trait {
                                self_type: group_self_type,
                                trait_: TraitInstance::new(trait_item, params),
                                item: declaration,
                            }
                        } else {
                            error_details.push(ErrorDetail::new(
                                ErrorId::UnresolvedName,
                                group[0].ident(),
                                format!(
                                    "unavailable: multiple versions of {} are applicable",
                                    trait_instance.description_for_error(),
                                ),
                                None,
                                query.error_level,
                            ));
                            continue;
                        }
                    }
                };
                let item = &group[0];
                match self.check_associated_item(query, associated_item) {
                    Ok(found_item) => {
                        if query.only_in_scope
                            && !item
                                .trait_impl()
                                .trait_instance()
                                .trait_()
                                .is_in_scope(query.ctx, query.from_scope_path)?
                        {
                            if query.error_level == ErrorLevel::Detailed {
                                error_details.push(ErrorDetail::new(
                                    ErrorId::UnresolvedName,
                                    item.ident(),
                                    format!(
                                        "unavailable because trait `{}` is not in scope",
                                        item.trait_impl().trait_instance().trait_().ident()
                                    ),
                                    None,
                                    query.error_level,
                                ));
                            }
                            continue;
                        }
                        candidates.push(found_item);
                    }
                    Err(err) => {
                        push_error_detail(
                            &mut error_details,
                            &err,
                            query.error_level,
                            &format!(
                                "{} from {} is unavailable",
                                item.description_for_error(),
                                item.trait_impl().trait_instance().description_for_error(),
                            ),
                            item.ident(),
                        );
                    }
                }
            }
        }

        if candidates.is_empty() {
            if query.error_level == ErrorLevel::Detailed {
                let owner_package = self
                    .0
                    .get(receiver_owner_package)
                    .with_context(query.error_level, || {
                        format!("unknown package id: {receiver_owner_package:?}")
                    })?;
                let failed_candidates = owner_package.failed_impls_by_item_name(query.ident);
                const MAX_SHOWN: usize = 3;
                for (impl_, error) in failed_candidates.iter().take(MAX_SHOWN) {
                    error_details.push(ErrorDetail::new(
                        error.id(),
                        &impl_.impl_token,
                        "note: this impl failed to parse",
                        None,
                        query.error_level,
                    ));
                    error_details.extend_from_slice(error.details());
                }
                if let Some(hidden) = failed_candidates.len().checked_sub(MAX_SHOWN)
                    && hidden > 0
                {
                    error_details.push(ErrorDetail::new_spanless(
                        ErrorId::AssociatedItemNotFound,
                        format!(
                            "{hidden} more matching impl{} failed to parse",
                            if hidden == 1 { "" } else { "s" }
                        ),
                        query.error_level,
                    ));
                }
            }
            bail!(
                Error::new(
                    ErrorId::AssociatedItemNotFound,
                    query.ident,
                    "associated item not found",
                    "unresolved name",
                    query.error_level,
                )
                .with_details(&error_details)
            );
        } else if candidates.len() > 1 {
            let mut error = Error::new(
                ErrorId::AmbiguousAssociatedItem,
                query.ident,
                "multiple items with the same name are available",
                "ambiguous name",
                query.error_level,
            );

            for candidate in candidates {
                error = error.with_detail(candidate.ident(), "possible item here");
            }
            bail!(error);
        } else {
            Ok(candidates.remove(0))
        }
    }

    fn check_trait_impl(
        &self,
        ctx: Definitions<'_>,
        type_: &Type,
        trait_request: TraitRequest<'_>,
        trait_impl: &TraitImpl,
        knowns: &Knowns,
        error_level: ErrorLevel,
    ) -> Result<ResolvedTraitImpl> {
        let impl_scope_path = trait_impl.impl_scope_path().cloned();
        let trait_impl = trait_impl.resolved(ctx, error_level)?;
        if trait_impl.type_() == type_ && trait_request.matches(trait_impl.trait_instance()) {
            return Ok(trait_impl);
        }

        if trait_impl.generics().params().is_empty() {
            if trait_impl.type_() != type_ {
                bail!(Error::new(
                    ErrorId::Internal,
                    &trait_impl.syn_item().impl_token,
                    format!(
                        "this `impl` is for `{}`, not `{}`",
                        trait_impl.type_(),
                        type_
                    ),
                    "not applicable",
                    error_level,
                ));
            } else {
                bail!(Error::new(
                    ErrorId::Internal,
                    &trait_impl.syn_item().impl_token,
                    format!(
                        "`{}` implements trait `{}`, not `{}`",
                        trait_impl.type_(),
                        trait_impl.trait_instance(),
                        trait_request
                    ),
                    "not applicable",
                    error_level,
                ));
            }
        }
        let mut points: Vec<InferencePoint> = vec![
            InferenceTypePoint {
                expected: type_.clone(),
                provided: trait_impl.type_().clone(),
            }
            .into(),
        ];
        let is_partial = trait_request.is_partial();
        if let TraitRequest::Instance(trait_) | TraitRequest::Partial(trait_) = trait_request {
            for (expected, provided) in trait_
                .params()
                .iter()
                .zip(trait_impl.trait_instance().params())
            {
                if is_partial && expected.as_type().is_some_and(Type::is_inference_variable) {
                    continue;
                }
                points.push(
                    InferenceParamPoint {
                        expected: expected.clone(),
                        provided: provided.clone(),
                    }
                    .into(),
                );
            }
        }
        let mut mapping = infer_params(&points, error_level).map_err(|_err| {
            Error::new(
                ErrorId::Internal,
                &trait_impl.syn_item().impl_token,
                "this `impl` is not applicable (cannot infer generic params)",
                "not applicable",
                error_level,
            )
        })?;
        // Whether the candidate applies is decided from its self type and trait instance
        // alone, before the impl as a whole is substituted. Substituting it also substitutes
        // its items, and resolving an associated type in an item's signature asks for an impl
        // again -- so a candidate that was never going to match can send the search round in
        // circles. `core`'s `impl<T> BitOr<NonZero<T>> for T where T: BitOr<Output = T>` is
        // one: proving `i8: BitOr` offers it as a candidate, and substituting its
        // `fn bitor(self, rhs: NonZero<T>) -> <T as BitOr>::Output` asks for `i8: BitOr`
        // once more, forever. Checked here, it is rejected the moment its `Rhs` turns out to
        // be `NonZero<i8>` rather than `i8`.
        //
        // `ResolvedTraitImpl::substitute_params` derives both the same way, so nothing is
        // lost by asking before it rather than after.
        let new_type = trait_impl
            .type_()
            .substitute_params(SubstitutionContext::new(ctx, &mapping, knowns, error_level))?;
        if new_type != *type_ {
            bail!(Error::new(
                ErrorId::Internal,
                &trait_impl.syn_item().impl_token,
                format!(
                    "this `impl` is not applicable: type mismatch after substitution: \
                     looking for `{type_}`, got `{new_type}`"
                ),
                "not applicable",
                error_level,
            ));
        }
        let new_trait_instance = trait_impl
            .trait_instance()
            .substitute_params(SubstitutionContext::new(ctx, &mapping, knowns, error_level))?;
        if !trait_request.matches(&new_trait_instance) {
            bail!(Error::new(
                ErrorId::Internal,
                &trait_impl.syn_item().impl_token,
                format!(
                    "this `impl` is not applicable: trait mismatch after substitution: \
                     looking for `{trait_request}`, got `{new_trait_instance}`"
                ),
                "not applicable",
                error_level,
            ));
        }
        // A parameter absent from both can still be pinned by an equality constraint:
        // `impl<'a, I: Iterator<Item = &'a T>, T: Clone> Iterator for Cloned<I>` names `T`
        // nowhere else, and left unmapped, `<Cloned<I> as Iterator>::Item` would come out as
        // that impl's own `T`. Done only now that the candidate is known to apply, for the
        // reason above: the projection asks for another impl.
        //
        // A parameter that does occur in either is settled, even when `mapping` has no entry
        // for it: an identity match -- a call inside the impl, on its own `Vec<T, A>` -- adds
        // nothing to it.
        let settled: Vec<&Type> = trait_impl
            .type_()
            .all_inner_types()
            .chain(
                trait_impl
                    .trait_instance()
                    .params()
                    .iter()
                    .filter_map(|param| param.as_type())
                    .flat_map(|type_| type_.all_inner_types()),
            )
            .collect();
        apply_associated_type_bounds(
            ctx,
            trait_impl.generics(),
            &settled,
            &mut mapping,
            knowns,
            error_level,
        )?;
        // `infer_params` builds its points from the impl's self type and trait instance, plus
        // the equality constraints that those settle, so a parameter absent from all of them
        // cannot be in `mapping` at all. The self type and trait instance with `mapping`
        // applied therefore pin it exactly -- and unlike the `TraitRequest` they were checked
        // against, they do not distinguish a `Path` request from an `Instance` one that resolved
        // to the same place.
        let substitution_context = SubstitutionContext::new(ctx, &mapping, knowns, error_level);
        // Verified before the cache is consulted, so a failure caused by the caller's knowns is
        // never stored under a key that does not mention them. Reading the impl's bounds out here
        // is safe even while the impl is still being parsed: the skeleton it publishes carries
        // its `params` in full, and only its items are missing.
        trait_impl
            .generics()
            .bounds()
            .substitute_params(substitution_context)?;
        let key = TraitImplInstantiation {
            impl_scope_path,
            type_: new_type,
            trait_instance: new_trait_instance,
        };
        ctx.global_caches.trait_impls.get_or_compute_partial(
            &key,
            || {
                Error::new(
                    ErrorId::CyclicDefinition,
                    &trait_impl.syn_item().impl_token,
                    format!(
                        "cannot instantiate `impl {} for {}` because it depends on itself",
                        key.trait_instance, key.type_
                    ),
                    "cyclic definition",
                    error_level,
                )
            },
            |partial| trait_impl.substitute_params(substitution_context, Some(partial)),
        )
    }

    /// Search for trait implementations on `type_` matching the specified trait instance or path.
    ///
    /// If any near-miss was rejected, the reason of the rejection is added to `error_details`.
    ///
    /// Memoized: the same handful of questions are asked over and over while code runs, and
    /// the scan itself is not cheap -- it compares the trait path of every impl registered
    /// for the type's key.
    fn collect_trait_impls(
        &self,
        ctx: Definitions<'_>,
        type_: &Type,
        trait_: TraitRequest<'_>,
        knowns: &Knowns,
        error_level: ErrorLevel,
        error_details: Option<&mut Vec<ErrorDetail>>,
    ) -> Result<Vec<ResolvedTraitImpl>> {
        // Unlike the substitution caches, this one answers a lookup, and the caller's knowns
        // decides whether a candidate's bounds verify -- so they are part of the question and
        // cannot be left out of the key. Rather than key on them, only cache the empty case:
        // every query made while code is running has empty knowns, a non-empty one arrives
        // during item resolution and is not repeated.
        if !knowns.is_empty() {
            return self.search_trait_impls(ctx, type_, trait_, knowns, error_level, error_details);
        }
        let key = TraitImplQuery {
            type_: type_.clone(),
            trait_: trait_.to_key(),
            strict_bounds: ctx.strict_bounds(),
        };
        let (candidates, details) =
            ctx.global_caches
                .trait_impl_queries
                .get_or_compute(&key, error_level, || {
                    let mut details = Vec::new();
                    let candidates = self.search_trait_impls(
                        ctx,
                        type_,
                        trait_,
                        knowns,
                        error_level,
                        Some(&mut details),
                    )?;
                    Ok((candidates, details))
                })?;
        if let Some(error_details) = error_details {
            error_details.extend_from_slice(&details);
        }
        Ok(candidates)
    }

    /// The packages an impl of the trait at `trait_path`, with the arguments `trait_args`,
    /// can be in when it is an impl for `type_`.
    fn packages_with_impls<'a>(
        &self,
        type_: &'a Type,
        trait_path: &'a TraitPath,
        trait_args: &'a [ParameterValue],
    ) -> Vec<&'a PackageId> {
        let mut package_ids = vec![type_.owner_package()];
        let trait_package_id = trait_path.parent_scope_path.package_id();
        if type_.owner_package() != trait_package_id {
            package_ids.push(trait_package_id);
        }
        // The orphan rule lets an impl live with any type it names, not only with the self
        // type or the trait: `impl From<Box<T>> for Pin<Box<T>>` is in `alloc`, while `Pin`
        // and `From` are both in `core`.
        let named_types = type_.all_inner_types().chain(
            trait_args
                .iter()
                .filter_map(|arg| match arg {
                    ParameterValue::Type(type_) => Some(type_),
                    ParameterValue::Const(_) => None,
                })
                .flat_map(Type::all_inner_types),
        );
        for named in named_types {
            let package_id = named.owner_package();
            if !package_ids.contains(&package_id) && self.0.contains_key(package_id) {
                package_ids.push(package_id);
            }
        }
        package_ids
    }

    /// The impls of the trait of `goal` that the shape of its self type does not rule out,
    /// for a self type and trait arguments that can contain inference variables.
    ///
    /// Whether one of them applies is not decided here: see
    /// [`InferTable::match_impl`](crate::infer::InferTable::match_impl).
    fn candidate_trait_impls(&self, goal: &TraitPredicate) -> Result<Vec<&TraitImpl>> {
        let trait_path = goal.trait_.trait_().trait_path();
        let key = TypeKey::of(&goal.self_type);
        let mut impl_lists: Vec<&Vec<TraitImpl>> = Vec::new();
        if goal.self_type.has_unknowns() || goal.trait_.has_unknowns() {
            // What is not known can turn out to be a type of any package, and an unknown
            // part of the self type can be under any key.
            for package in self.0.values() {
                for (impl_key, impls) in package.trait_impls() {
                    if impl_key.may_unify(&key) {
                        impl_lists.push(impls);
                    }
                }
            }
        } else {
            let package_ids =
                self.packages_with_impls(&goal.self_type, trait_path, goal.trait_.params());
            let lookup_keys = key.lookup_keys();
            for package_id in package_ids {
                let package = self
                    .0
                    .get(package_id)
                    .with_context(ErrorLevel::Detailed, || {
                        format!("unknown package id: {package_id:?}")
                    })?;
                impl_lists.extend(
                    lookup_keys
                        .iter()
                        .filter_map(|lookup_key| package.trait_impls().get(lookup_key)),
                );
            }
        }
        let candidates = impl_lists
            .into_iter()
            .flatten()
            .filter(|impl_| impl_.trait_instance().trait_().trait_path() == trait_path)
            .collect();
        Ok(candidates)
    }

    fn search_trait_impls(
        &self,
        ctx: Definitions<'_>,
        type_: &Type,
        trait_: TraitRequest<'_>,
        knowns: &Knowns,
        error_level: ErrorLevel,
        mut error_details: Option<&mut Vec<ErrorDetail>>,
    ) -> Result<Vec<ResolvedTraitImpl>> {
        let trait_args = match trait_ {
            TraitRequest::Instance(instance) | TraitRequest::Partial(instance) => instance.params(),
            TraitRequest::Path(_) => &[],
        };
        let package_ids = self.packages_with_impls(type_, trait_.trait_path(), trait_args);
        let mut candidates = Vec::new();
        for package_id in package_ids {
            let package = self.0.get(package_id).with_context(error_level, || {
                format!("unknown package id: {package_id:?}")
            })?;
            let keys_to_search = TypeKey::of(type_).lookup_keys();

            for impl_ in keys_to_search
                .iter()
                .flat_map(|key| package.trait_impls().get(key))
                .flatten()
                .filter(|impl_| impl_.trait_instance().trait_().trait_path() == trait_.trait_path())
            {
                match self.check_trait_impl(ctx, type_, trait_, impl_, knowns, error_level) {
                    Ok(item) => {
                        candidates.push(item);
                    }
                    Err(err) => {
                        if error_level == ErrorLevel::Detailed
                            && let Some(error_details) = error_details.as_deref_mut()
                        {
                            error_details.extend_from_slice(err.details());
                        }
                    }
                }
            }
        }
        Ok(candidates)
    }

    /// Search for trait implementations on `type_` matching the specified trait instance or path.
    ///
    /// Returns an empty vector if there is no matching impl.
    /// Use [`Self::trait_impls`] instead if the impl is expected to exist.
    fn find_trait_impls(
        &self,
        ctx: Definitions<'_>,
        type_: &Type,
        trait_: TraitRequest<'_>,
        knowns: &Knowns,
        error_level: ErrorLevel,
    ) -> Result<Vec<ResolvedTraitImpl>> {
        self.collect_trait_impls(ctx, type_, trait_, knowns, error_level, None)
    }

    /// Search for trait implementations on `type_` matching the specified trait instance or path.
    ///
    /// Returns an error if there is no matching impl.
    fn trait_impls(
        &self,
        ctx: Definitions<'_>,
        type_: &Type,
        trait_: TraitRequest<'_>,
        knowns: &Knowns,
        error_level: ErrorLevel,
    ) -> Result<Vec<ResolvedTraitImpl>> {
        let mut error_details = Vec::new();
        let candidates = self.collect_trait_impls(
            ctx,
            type_,
            trait_,
            knowns,
            error_level,
            Some(&mut error_details),
        )?;
        if candidates.is_empty() {
            bail!(
                Error::new_spanless_with_secondary(
                    ErrorId::MissingTraitImpl,
                    format!(
                        "{} is not implemented for {}",
                        trait_.description_for_error(),
                        type_.description_for_error()
                    ),
                    "trait not implemented",
                    error_level,
                )
                .with_details(&error_details)
            );
        }
        Ok(candidates)
    }

    /// Returns the sole candidate, or `None` if there aren't any candidates.
    /// Returns an error if there are multiple candidates.
    fn single_candidate_or_err(
        candidates: Vec<ResolvedTraitImpl>,
        type_: &Type,
        trait_: TraitRequest<'_>,
    ) -> Result<Option<ResolvedTraitImpl>> {
        if candidates.len() > 1 {
            let mut error = Error::new_without_snippet(
                ErrorId::ConflictingTraitImpl,
                &candidates[0].syn_item().impl_token,
                format!(
                    "conflicting implementations of trait `{}` for type `{}`",
                    trait_, type_
                ),
                ErrorLevel::Detailed,
            );
            for candidate in candidates {
                error = error.with_detail(
                    &candidate.syn_item().impl_token,
                    "matching implementation here",
                );
            }
            bail!(error);
        }
        Ok(candidates.into_iter().next())
    }

    /// Find a trait implementation on `type_` matching the specified trait instance or path.
    ///
    /// Returns `None` if the trait is not implemented.
    /// Returns an error if multiple conflicting impls were found.
    fn find_trait_impl(
        &self,
        ctx: Definitions<'_>,
        type_: &Type,
        trait_: TraitRequest<'_>,
        knowns: &Knowns,
        error_level: ErrorLevel,
    ) -> Result<Option<ResolvedTraitImpl>> {
        let candidates = self.find_trait_impls(ctx, type_, trait_, knowns, error_level)?;
        Self::single_candidate_or_err(candidates, type_, trait_)
    }

    /// Find a trait implementation on `type_` matching the specified trait instance or path.
    ///
    /// Returns an error if multiple conflicting impls were found, or if no impl was found.
    fn trait_impl(
        &self,
        ctx: Definitions<'_>,
        type_: &Type,
        trait_: TraitRequest<'_>,
        knowns: &Knowns,
        error_level: ErrorLevel,
    ) -> Result<ResolvedTraitImpl> {
        let candidates = self.trait_impls(ctx, type_, trait_, knowns, error_level)?;
        Self::single_candidate_or_err(candidates, type_, trait_)?
            .context(error_level, "unexpected empty vec")
    }

    fn trait_impls_for_type<'a>(
        &'a self,
        package_id: &PackageId,
        type_: &Type,
    ) -> Result<impl Iterator<Item = &'a TraitImpl>> {
        let package = self
            .0
            .get(package_id)
            .with_context(ErrorLevel::Detailed, || {
                format!("unknown package id: {package_id:?}")
            })?;
        Ok(package
            .trait_impls()
            .get(&TypeKey::of(type_))
            .map(|v| &v[..])
            .unwrap_or(&[])
            .iter())
    }

    fn all_trait_impls<'a>(&'a self, type_: &Type) -> impl Iterator<Item = &'a TraitImpl> {
        let key = TypeKey::of(type_);
        self.0.values().flat_map(move |package| {
            package
                .trait_impls()
                .get(&key)
                .map(|v| &v[..])
                .unwrap_or(&[])
                .iter()
        })
    }

    pub fn struct_item(&self, struct_scope_path: &ScopePath) -> Result<&StructItem> {
        let Some((parent_path, ScopePathComponent::Type(ident))) = struct_scope_path.split_last()
        else {
            bail!(ErrorLevel::Detailed, "invalid struct path");
        };
        self.scope(&parent_path)?
            .type_namespace
            .get(&ident)
            .context(ErrorLevel::Detailed, "invalid struct path (not found)")?
            .kind
            .as_struct()
            .context(ErrorLevel::Detailed, "invalid struct path (not a struct)")
    }

    pub fn union_item(&self, union_scope_path: &ScopePath) -> Result<&UnionItem> {
        let Some((parent_path, ScopePathComponent::Type(ident))) = union_scope_path.split_last()
        else {
            bail!(ErrorLevel::Detailed, "invalid union path");
        };
        self.scope(&parent_path)?
            .type_namespace
            .get(&ident)
            .context(ErrorLevel::Detailed, "invalid union path (not found)")?
            .kind
            .as_union()
            .context(ErrorLevel::Detailed, "invalid union path (not a union)")
    }

    pub fn enum_item(&self, enum_scope_path: &ScopePath) -> Result<&EnumItem> {
        let Some((parent_path, ScopePathComponent::Type(ident))) = enum_scope_path.split_last()
        else {
            bail!(ErrorLevel::Detailed, "invalid enum path");
        };
        self.scope(&parent_path)?
            .type_namespace
            .get(&ident)
            .context(ErrorLevel::Detailed, "invalid enum path (not found)")?
            .kind
            .as_enum()
            .context(ErrorLevel::Detailed, "invalid enum path (not an enum)")
    }

    /// Bounds declared directly by whatever owns `scope_path`, computed on first request.
    ///
    /// Bounds used to be a by-product: each `*Definition::parse` computed them and pushed
    /// them into the scope, so asking a scope whose definition had not been resolved yet
    /// silently produced none. That made the answer depend on resolution order -- an
    /// associated type in a function signature resolved before the signature's own bounds
    /// were stored, and so could not be found. Now the request itself does the work.
    fn scope_bounds(
        &self,
        context: Definitions<'_>,
        scope_path: &ScopePath,
        knowns: &Knowns,
        error_level: ErrorLevel,
    ) -> Result<Bounds> {
        let Some(package) = self.0.get(scope_path.package_id()) else {
            return Ok(Bounds::empty());
        };
        package.caches().bounds.get_or_compute(
            scope_path,
            || {
                Error::new_spanless(
                    ErrorId::CyclicDefinition,
                    format!(
                        "cannot resolve bounds of `{scope_path}` because they depend on themselves"
                    ),
                    error_level,
                )
            },
            || self.parse_scope_bounds(context, scope_path, knowns, error_level),
        )
    }

    fn parse_scope_bounds(
        &self,
        context: Definitions<'_>,
        scope_path: &ScopePath,
        knowns: &Knowns,
        error_level: ErrorLevel,
    ) -> Result<Bounds> {
        let Some((parent_path, component)) = scope_path.split_last() else {
            return Ok(Bounds::empty());
        };
        match component {
            ScopePathComponent::Trait(ident) => {
                let item = self
                    .scope(&parent_path)?
                    .type_namespace
                    .get(&ident)
                    .context(error_level, "item not found for trait scope")?;
                match &item.kind {
                    TypeNamespaceItemKind::Trait(item) => item.bounds(context, error_level),
                    // A trait alias shares the shape of a trait's scope, but its own bounds
                    // are only those of its generic parameters: what it names is not a bound
                    // on it, it is what it stands for.
                    TypeNamespaceItemKind::TraitAlias(item) => Bounds::parse(
                        context,
                        scope_path,
                        knowns,
                        item.syn_generics(),
                        error_level,
                    ),
                    _ => bail!(error_level, "trait item not found for trait scope"),
                }
            }
            ScopePathComponent::Impl(_) => {
                let Some(impl_ref) = self.impl_by_scope(scope_path) else {
                    // An `impl` whose self type we could not parse never made it into the
                    // registry, so there is nothing to read its generics off.
                    return Ok(Bounds::empty());
                };
                let Some(syn_item) = impl_ref.syn_item() else {
                    return Ok(Bounds::empty());
                };
                Bounds::parse(context, scope_path, knowns, &syn_item.generics, error_level)
            }
            ScopePathComponent::Function(ident) => {
                let generics = match self.enclosing_item_syn(&parent_path) {
                    Some(EnclosingItem::Impl(item)) => {
                        item.items.iter().find_map(|item| match item {
                            syn::ImplItem::Fn(item) if item.sig.ident == ident => {
                                Some(item.sig.generics.clone())
                            }
                            _ => None,
                        })
                    }
                    Some(EnclosingItem::Trait(item)) => {
                        item.items.iter().find_map(|item| match item {
                            syn::TraitItem::Fn(item) if item.sig.ident == ident => {
                                Some(item.sig.generics.clone())
                            }
                            _ => None,
                        })
                    }
                    None => self
                        .scope(&parent_path)?
                        .value_namespace
                        .get(&ident)
                        .and_then(|item| item.kind.as_function())
                        .map(|item| item.syn_generics().clone()),
                };
                match generics {
                    Some(generics) => {
                        Bounds::parse(context, scope_path, knowns, &generics, error_level)
                    }
                    None => Ok(Bounds::empty()),
                }
            }
            ScopePathComponent::Type(ident) => {
                let generics = match self.enclosing_item_syn(&parent_path) {
                    Some(EnclosingItem::Impl(item)) => {
                        item.items.iter().find_map(|item| match item {
                            syn::ImplItem::Type(item) if item.ident == ident => {
                                Some(item.generics.clone())
                            }
                            _ => None,
                        })
                    }
                    Some(EnclosingItem::Trait(item)) => {
                        item.items.iter().find_map(|item| match item {
                            syn::TraitItem::Type(item) if item.ident == ident => {
                                Some(item.generics.clone())
                            }
                            _ => None,
                        })
                    }
                    None => self
                        .scope(&parent_path)?
                        .type_namespace
                        .get(&ident)
                        .and_then(|item| item.kind.syn_generics()),
                };
                match generics {
                    Some(generics) => {
                        Bounds::parse(context, scope_path, knowns, &generics, error_level)
                    }
                    None => Ok(Bounds::empty()),
                }
            }
            ScopePathComponent::Module(_)
            | ScopePathComponent::Closure(_)
            | ScopePathComponent::Block(_)
            | ScopePathComponent::MatchArm { .. }
            | ScopePathComponent::ForLoop(_)
            | ScopePathComponent::IfThen(_)
            | ScopePathComponent::WhileLoop(_) => Ok(Bounds::empty()),
        }
    }

    /// The `impl` or `trait` syntax directly enclosing `scope_path`, if any.
    fn enclosing_item_syn(&self, scope_path: &ScopePath) -> Option<EnclosingItem> {
        match scope_path.components().last()? {
            ScopePathComponent::Impl(_) => Some(EnclosingItem::Impl(
                self.impl_by_scope(scope_path)?.syn_item()?.clone(),
            )),
            ScopePathComponent::Trait(ident) => {
                let parent = scope_path.parent()?;
                let trait_item = self
                    .scope(&parent)
                    .ok()?
                    .type_namespace
                    .get(ident)?
                    .kind
                    .as_trait()?;
                Some(EnclosingItem::Trait(trait_item.syn_item().clone()))
            }
            _ => None,
        }
    }

    fn impl_by_scope(&self, scope_path: &ScopePath) -> Option<&ImplRef> {
        self.0
            .get(scope_path.package_id())?
            .impl_by_scope(scope_path)
    }
}

/// A read-only view of the scope graph: scopes, namespaces, imports, type parameters.
///
/// It deliberately cannot reach the impl registries or any definition, so a stage holding
/// one -- import resolution, visibility resolution -- cannot re-enter item type resolution.
/// That used to be enforced only by a runtime `PathContext` check.
#[derive(Debug, Clone, Copy)]
pub struct ItemGraph<'a>(&'a Packages);

impl<'a> ItemGraph<'a> {
    pub fn new(packages: &'a Packages) -> Self {
        Self(packages)
    }

    pub fn scope(&self, path: &ScopePath) -> Result<&'a Scope> {
        self.0.scope(path)
    }

    pub fn walker(&self, start_path: ScopePath) -> ScopeWalker<'a> {
        self.0.walker(start_path)
    }

    pub fn extern_prelude(&self, package_id: &PackageId) -> Result<&'a IndexMap<Ident, PackageId>> {
        self.0.extern_prelude(package_id)
    }

    pub fn struct_item(&self, struct_scope_path: &ScopePath) -> Result<&'a StructItem> {
        self.0.struct_item(struct_scope_path)
    }

    pub fn enum_item(&self, enum_scope_path: &ScopePath) -> Result<&'a EnumItem> {
        self.0.enum_item(enum_scope_path)
    }

    pub fn union_item(&self, union_scope_path: &ScopePath) -> Result<&'a UnionItem> {
        self.0.union_item(union_scope_path)
    }

    pub fn trait_item(&self, trait_path: &TraitPath) -> Result<&'a TraitItem> {
        self.0.trait_item(trait_path)
    }
}

/// What a path resolution is allowed to do.
///
/// Path resolution runs at every stage, but not every stage may resolve items to definitions:
/// import resolution and visibility resolution must not, or they would re-enter the stage that
/// depends on them. That used to be a runtime check on `PathContext`; now the caller simply
/// cannot supply the capability -- it hands over an [`ItemGraph`] and the impl lookups
/// disable themselves.
#[derive(Debug, Clone, Copy, From)]
pub enum ResolverEnv<'a> {
    /// Names only. Cannot reach impls or definitions.
    Items(ItemGraph<'a>),
    /// Names plus item resolution.
    Definitions(Definitions<'a>),
}

impl<'a> ResolverEnv<'a> {
    pub fn item_graph(self) -> ItemGraph<'a> {
        match self {
            ResolverEnv::Items(items) => items,
            ResolverEnv::Definitions(definitions) => definitions.item_graph,
        }
    }

    /// The definition-resolving capability, if this resolution has it.
    pub fn definitions(self) -> Option<Definitions<'a>> {
        match self {
            ResolverEnv::Items(_) => None,
            ResolverEnv::Definitions(definitions) => Some(definitions),
        }
    }

    /// The definition-resolving capability, or an error explaining that this path cannot be
    /// resolved at this stage.
    ///
    /// Reached when a path needs an item's type to continue -- descending through a type
    /// alias, say -- from a stage that must not resolve types. In an import that means the
    /// path is not a legal import path.
    pub fn require_definitions(
        self,
        spanned: &impl Spanned,
        error_level: ErrorLevel,
    ) -> Result<Definitions<'a>> {
        self.definitions().ok_or_else(|| {
            Error::new(
                ErrorId::UnresolvedNameInPath,
                spanned,
                "cannot resolve this path here: it requires resolving a type, \
                 which is not possible at this stage",
                "unsupported path",
                error_level,
            )
        })
    }
}

/// Everything a stage from item type resolution onward may use: the [`ItemGraph`], the impl
/// registries, resolution of items to definitions, and the memory that const evaluation runs
/// against.
///
/// `Copy`, so it passes like the `&InterpreterContext` it replaced.
#[derive(Debug, Clone, Copy)]
pub struct Definitions<'a> {
    pub item_graph: ItemGraph<'a>,
    pub memory: &'a Memory,
    pub stack_config: StackConfig,
    /// Definitions with their type arguments applied, memoized across all packages.
    pub global_caches: &'a GlobalCaches,
    /// Whether a bound that cannot be decided counts as unsatisfied. See
    /// [`Self::with_strict_bounds`].
    strict_bounds: bool,
}

impl<'a> Definitions<'a> {
    pub fn new(
        packages: &'a Packages,
        memory: &'a Memory,
        stack_config: StackConfig,
        global_caches: &'a GlobalCaches,
    ) -> Self {
        Self {
            item_graph: ItemGraph::new(packages),
            memory,
            stack_config,
            global_caches,
            strict_bounds: false,
        }
    }

    /// Produce a context object with `strict_bounds` flag enabled.
    /// Use it for a speculative question -- "would this impl apply?" -- whose answer is
    /// needed now and is not going to be revisited.
    pub fn with_strict_bounds(mut self) -> Self {
        self.strict_bounds = true;
        self
    }

    /// Whether an undecidable bound counts as unsatisfied.
    pub fn strict_bounds(&self) -> bool {
        self.strict_bounds
    }

    fn packages(&self) -> &'a Packages {
        self.item_graph.0
    }

    /// Memoized definitions of one package's items.
    pub fn package_caches(&self, package_id: &PackageId) -> Result<&'a PackageCaches> {
        Ok(self.packages().package(package_id)?.caches())
    }

    /// The body of the anonymous const `expr`, written in `scope_path`.
    ///
    /// `None` means scope initialization never walked the type this expression sits in --
    /// a gap in [`prepare_const_args_in_type`](crate::init_scopes::prepare_const_args_in_type),
    /// not something a program can cause.
    pub fn const_arg_body(
        &self,
        scope_path: &ScopePath,
        expr: &Arc<syn::Expr>,
    ) -> Result<Option<&'a Arc<scoped::Expr>>> {
        Ok(self
            .packages()
            .package(scope_path.package_id())?
            .const_arg_body(scope_path, expr))
    }

    pub fn associated_item(
        &self,
        query: &mut AssociatedItemQuery<'_>,
    ) -> Result<ImplItemDefinition> {
        self.packages().associated_item(query)
    }

    /// See [`Packages::trait_declared_item`].
    pub fn trait_declared_item(
        &self,
        query: &mut AssociatedItemQuery<'_>,
        trait_instance: &TraitInstance,
    ) -> Result<ImplItemDefinition> {
        self.packages().trait_declared_item(query, trait_instance)
    }

    pub fn trait_impls(
        &self,
        type_: &Type,
        trait_: TraitRequest<'_>,
        knowns: &Knowns,
        error_level: ErrorLevel,
    ) -> Result<Vec<ResolvedTraitImpl>> {
        self.packages()
            .trait_impls(*self, type_, trait_, knowns, error_level)
    }

    pub fn trait_impl(
        &self,
        type_: &Type,
        trait_: TraitRequest<'_>,
        knowns: &Knowns,
        error_level: ErrorLevel,
    ) -> Result<ResolvedTraitImpl> {
        self.packages()
            .trait_impl(*self, type_, trait_, knowns, error_level)
    }

    /// The impl of `trait_` for `type_`, or `None` if the trait is not implemented.
    ///
    /// Prefer this over [`Self::trait_impl`] wherever a missing impl is an expected answer
    /// rather than a diagnostic -- it does not pay to describe the absence.
    pub fn find_trait_impl(
        &self,
        type_: &Type,
        trait_: TraitRequest<'_>,
        knowns: &Knowns,
        error_level: ErrorLevel,
    ) -> Result<Option<ResolvedTraitImpl>> {
        self.packages()
            .find_trait_impl(*self, type_, trait_, knowns, error_level)
    }

    /// See [`Packages::candidate_trait_impls`].
    pub fn candidate_trait_impls(&self, goal: &TraitPredicate) -> Result<Vec<&'a TraitImpl>> {
        self.packages().candidate_trait_impls(goal)
    }

    /// The trait impl declared at `scope_path`, if that is one.
    pub fn trait_impl_by_scope(&self, scope_path: &ScopePath) -> Option<&'a TraitImpl> {
        match self.packages().impl_by_scope(scope_path)? {
            ImplRef::Trait(trait_impl) => Some(trait_impl),
            ImplRef::Inherent(_) => None,
        }
    }

    pub fn trait_impls_for_type(
        &self,
        package_id: &PackageId,
        type_: &Type,
    ) -> Result<impl Iterator<Item = &'a TraitImpl>> {
        self.packages().trait_impls_for_type(package_id, type_)
    }

    pub fn all_trait_impls(&self, type_: &Type) -> impl Iterator<Item = &'a TraitImpl> {
        self.packages().all_trait_impls(type_)
    }

    pub fn is_copy(&self, type_: &Type, knowns: &Knowns) -> bool {
        // There is no `impl Copy` for tuples in core source, so we have to hardcode it.
        if let Type::Tuple(type_) = type_ {
            return type_.fields().iter().all(|t| self.is_copy(t, knowns));
        }

        // A closure is `Copy` when every capture it holds is: a shared reference to the
        // local, or a `Copy` value moved in. There is no explicit impl.
        let closure_path_and_params = match type_ {
            Type::Struct(struct_type) if struct_type.is_closure() => {
                Some((struct_type.struct_scope_path(), Some(struct_type.params())))
            }
            // Before desugaring the same closure is named by its own type instead. It
            // carries no arguments and requires no substitution because it only exists
            // in a non-substituted state.
            Type::Closure(closure_type) => Some((closure_type.closure_scope_path(), None)),
            _ => None,
        };
        if let Some((closure_scope_path, params)) = closure_path_and_params {
            // Straight from the registry rather than through `StructType::struct_definition`:
            // this is asked while the closure is still being desugared, and that memo keeps
            // failures, so the "not registered yet" answer would be stored otherwise.
            let Ok(caches) = self.package_caches(closure_scope_path.package_id()) else {
                return false;
            };
            let resolved_closures = caches.resolved_closures.lock();
            let Some(resolved) =
                resolved_closures.get(&ClosureType::new(closure_scope_path.clone()))
            else {
                return false;
            };
            let field_types = resolved
                .struct_definition
                .fields()
                .fields()
                .map(|field| field.type_().clone())
                .collect::<Vec<_>>();
            // The captures are declared in terms of the enclosing item's parameters, so
            // whether they are `Copy` is a question about this instantiation of them.
            let mapping = params
                .map(|params| resolved.struct_definition.params().create_mapping(params))
                .transpose();
            drop(resolved_closures);
            let Ok(mapping) = mapping else {
                return false;
            };
            let empty_knowns = Knowns::empty();
            let field_types = if let Some(mapping) = &mapping {
                // `Minimal`: the answer is a bool, so nothing here can report what went
                // wrong.
                let context =
                    SubstitutionContext::new(*self, mapping, &empty_knowns, ErrorLevel::Minimal);
                let Ok(field_types) = field_types
                    .iter()
                    .map(|type_| type_.substitute_params(context))
                    .collect::<Result<Vec<_>>>()
                else {
                    return false;
                };
                field_types
            } else {
                field_types
            };
            return field_types.iter().all(|type_| self.is_copy(type_, knowns));
        }

        // A bound is the only thing that can answer this for a type parameter: there is no
        // `impl Copy for T` to find, only `T: Copy` at the point the body was written.
        if knowns
            .trait_impls(type_)
            .iter()
            .any(|instance| instance.trait_().trait_path() == &WELL_KNOWN.traits.copy)
        {
            return true;
        }

        // `Minimal`: the answer is a bool, so nothing here can report what went wrong.
        self.find_trait_impl(
            type_,
            TraitRequest::Path(&WELL_KNOWN.traits.copy),
            knowns,
            ErrorLevel::Minimal,
        )
        .is_ok_and(|impl_| impl_.is_some())
    }

    /// Bounds declared directly by whatever owns `scope_path`.
    pub fn scope_bounds(
        &self,
        scope_path: &ScopePath,
        knowns: &Knowns,
        error_level: ErrorLevel,
    ) -> Result<Bounds> {
        self.packages()
            .scope_bounds(*self, scope_path, knowns, error_level)
    }
}

fn push_error_detail(
    error_details: &mut Vec<ErrorDetail>,
    err: &Error,
    error_level: ErrorLevel,
    prefix: &str,
    spanned: &impl Spanned,
) {
    if error_level == ErrorLevel::Detailed {
        if err.id() == ErrorId::Internal {
            error_details.push(ErrorDetail::new(
                ErrorId::UnresolvedName,
                spanned,
                format!("{}: {}", prefix, err.message()),
                None,
                error_level,
            ));
            error_details.extend_from_slice(&err.details()[1..]);
        } else {
            error_details.push(ErrorDetail::new(
                ErrorId::UnresolvedName,
                spanned,
                format!("{prefix}:"),
                None,
                error_level,
            ));
            error_details.extend_from_slice(err.details());
        }
    }
}

#[derive(Debug)]
pub struct AssociatedItemQuery<'a> {
    pub ctx: Definitions<'a>,
    pub self_type: &'a Type,
    pub ident: &'a Ident,
    pub only_methods_with_receiver: bool,
    /// Leave out inherent impls.
    pub only_trait_items: bool,
    pub only_in_scope: bool,
    pub from_scope_path: &'a ScopePath,
    pub namespace: Option<NamespaceKind>,
    /// The trait the item has to come from, when the path named one -- as
    /// `<T as Display>::fmt` does. `None` searches every trait in scope, which is what a
    /// method call or a `T::item` path wants.
    pub trait_: Option<TraitRequest<'a>>,
    pub knowns: &'a Knowns,
    pub unknown_factory: Option<&'a mut UnknownFactory>,
    pub error_level: ErrorLevel,
}

#[derive(Debug, Clone, Copy, From)]
pub enum TraitRequest<'a> {
    #[from]
    Instance(&'a TraitInstance),
    /// Like `Instance`, but a bare inference variable among the arguments
    /// matches whatever the impl puts there, instead of having to agree with what the
    /// impl's self type already fixed. For inferring those arguments from the impls.
    Partial(&'a TraitInstance),
    #[from]
    Path(&'a TraitPath),
}

impl<'a> TraitRequest<'a> {
    fn to_key(self) -> TraitRequestKey {
        match self {
            TraitRequest::Instance(trait_instance) => {
                TraitRequestKey::Instance(trait_instance.clone())
            }
            TraitRequest::Partial(trait_instance) => {
                TraitRequestKey::Partial(trait_instance.clone())
            }
            TraitRequest::Path(trait_path) => TraitRequestKey::Path(trait_path.clone()),
        }
    }

    fn trait_path(self) -> &'a TraitPath {
        match self {
            TraitRequest::Instance(trait_instance) | TraitRequest::Partial(trait_instance) => {
                trait_instance.trait_().trait_path()
            }
            TraitRequest::Path(trait_path) => trait_path,
        }
    }

    pub fn matches(self, instance: &TraitInstance) -> bool {
        match self {
            TraitRequest::Instance(trait_instance) | TraitRequest::Partial(trait_instance) => {
                trait_instance == instance
                    || trait_instance.trait_().trait_path() == instance.trait_().trait_path()
                        && trait_instance.params().len() == instance.params().len()
                        && trait_instance
                            .params()
                            .iter()
                            .zip(instance.params())
                            .all(|param| match param {
                                (
                                    ParameterValue::Type(request_type),
                                    ParameterValue::Type(found_type),
                                ) => {
                                    found_type == request_type
                                        || type_substitutions(found_type, request_type).is_some()
                                }
                                (
                                    ParameterValue::Const(request_value),
                                    ParameterValue::Const(found_value),
                                ) => {
                                    found_value == request_value
                                        || const_substitutions(found_value, request_value).is_some()
                                }
                                // Param kind mismatch
                                _ => false,
                            })
            }

            TraitRequest::Path(trait_path) => trait_path == instance.trait_().trait_path(),
        }
    }

    fn description_for_error(&self) -> String {
        match self {
            TraitRequest::Instance(trait_instance) | TraitRequest::Partial(trait_instance) => {
                trait_instance.description_for_error()
            }
            TraitRequest::Path(trait_path) => format!("trait `{}`", trait_path),
        }
    }

    /// Returns `true` if the trait request is [`Partial`].
    ///
    /// [`Partial`]: TraitRequest::Partial
    #[must_use]
    pub fn is_partial(&self) -> bool {
        matches!(self, Self::Partial(..))
    }
}

impl Display for TraitRequest<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            TraitRequest::Instance(trait_instance) | TraitRequest::Partial(trait_instance) => {
                write!(f, "{}", trait_instance)
            }
            TraitRequest::Path(trait_path) => write!(f, "{}", trait_path),
        }
    }
}

pub fn find_matching_method(
    context: Definitions<'_>,
    from_scope_path: &ScopePath,
    receiver_type: &Type,
    method_name: &Ident,
    knowns: &Knowns,
    unknown_factory: &mut UnknownFactory,
    error_level: ErrorLevel,
) -> Result<MethodDefinition> {
    match find_matching_method_inner(
        context,
        from_scope_path,
        receiver_type,
        method_name,
        knowns,
        Some(unknown_factory),
        false,
        ErrorLevel::Minimal,
    ) {
        Ok(method) => Ok(method),
        Err(error) => {
            match error_level {
                ErrorLevel::Minimal => {
                    // Nobody will read the details; skip the second search.
                    bail!(error);
                }
                ErrorLevel::Detailed => {
                    let Err(error) = find_matching_method_inner(
                        context,
                        from_scope_path,
                        receiver_type,
                        method_name,
                        knowns,
                        Some(unknown_factory),
                        false,
                        error_level,
                    ) else {
                        bail!(error_level, "same find operation should return None again");
                    };

                    if error.id() == ErrorId::AssociatedItemNotFound {
                        // A method that was rejected only because a bound on it does not
                        // hold is not a missing method -- say so, the way rustc does,
                        // rather than claiming the name was never found.
                        let unsatisfied_bound = error
                            .details()
                            .iter()
                            .any(|detail| detail.id() == ErrorId::TraitBoundNotSatisfied);
                        let (message, secondary) = if unsatisfied_bound {
                            (
                                format!(
                                    "the method `{}` exists for {}, \
                                     but its trait bounds were not satisfied",
                                    method_name,
                                    receiver_type.description_for_error()
                                ),
                                "method cannot be called due to unsatisfied trait bounds",
                            )
                        } else {
                            (
                                format!(
                                    "no method `{}` found for {} in the current scope",
                                    method_name,
                                    receiver_type.description_for_error()
                                ),
                                "unresolved name",
                            )
                        };
                        bail!(error.with_first_message(message, Some(secondary.into())));
                    } else {
                        bail!(error);
                    }
                }
            }
        }
    }
}

/// Like [`find_matching_method`], but only looks at the methods of traits, whatever the
/// type has of its own.
pub fn find_matching_trait_method(
    context: Definitions<'_>,
    from_scope_path: &ScopePath,
    receiver_type: &Type,
    method_name: &Ident,
    knowns: &Knowns,
    unknown_factory: &mut UnknownFactory,
    error_level: ErrorLevel,
) -> Result<MethodDefinition> {
    find_matching_method_inner(
        context,
        from_scope_path,
        receiver_type,
        method_name,
        knowns,
        Some(unknown_factory),
        true,
        error_level,
    )
}

#[allow(clippy::too_many_arguments)]
fn find_matching_method_inner(
    context: Definitions<'_>,
    from_scope_path: &ScopePath,
    receiver_type: &Type,
    method_name: &Ident,
    knowns: &Knowns,
    unknown_factory: Option<&mut UnknownFactory>,
    only_trait_items: bool,
    error_level: ErrorLevel,
) -> Result<MethodDefinition> {
    let item = context.associated_item(&mut AssociatedItemQuery {
        ctx: context,
        self_type: receiver_type,
        ident: method_name,
        only_methods_with_receiver: true,
        only_trait_items,
        only_in_scope: true,
        from_scope_path,
        namespace: None,
        trait_: None,
        knowns,
        unknown_factory,
        error_level,
    })?;
    let method = match item {
        ImplItemDefinition::Method(method) => method,
        ImplItemDefinition::Const(_) => bail!(error_level, "requested method, got const"),
        ImplItemDefinition::Type(..) => bail!(error_level, "requested method, got type"),
    };
    Ok(method)
}

enum EnclosingItem {
    Impl(Arc<syn::ItemImpl>),
    Trait(Arc<syn::ItemTrait>),
}

#[derive(Debug, Clone)]
pub struct InferenceTypePoint {
    pub expected: Type,
    pub provided: Type,
}

#[derive(Debug, Clone)]
pub struct InferenceParamPoint {
    pub expected: ParameterValue,
    pub provided: ParameterValue,
}

#[derive(Debug, Clone, From)]
pub enum InferencePoint {
    Type(InferenceTypePoint),
    Param(InferenceParamPoint),
}

/// Extend `mapping` with the parameters of `params` that only an equality constraint names,
/// such as `T` in `I: Iterator<Item = &'a T>` once `I` is mapped. `settled` are the types
/// already pinned some other way. A constraint whose projection cannot be resolved yet is
/// skipped.
///
/// With strict bounds, a constraint is also checked, and an error returned when it does not
/// hold. That is decided here rather than with the rest of the bounds because it needs every
/// parameter of `params` settled: what remains in the constraint is then the caller's, and
/// rigid -- `<slice::Iter<T> as Iterator>::Item` is `&T`, which is not `T` for any `T`. The
/// ordinary verification only compares constraints that are fully concrete.
fn apply_associated_type_bounds(
    ctx: Definitions<'_>,
    params: &Parameters,
    settled: &[&Type],
    mapping: &mut ParamMapping,
    knowns: &Knowns,
    error_level: ErrorLevel,
) -> Result<()> {
    let mut unmapped: Vec<Type> = params
        .params()
        .iter()
        .filter(|param| !mapping.has_param(param))
        .filter_map(|param| param.as_type())
        .map(|param| Type::from(param.clone()))
        .filter(|param| !settled.contains(&param))
        .collect();
    let associated_type_bounds = || {
        params
            .bounds()
            .items()
            .iter()
            .filter_map(|bound| match bound {
                Bound::AssociatedType {
                    projection,
                    value,
                    span,
                } => Some((projection, value, span)),
                Bound::Type { .. } => None,
            })
    };
    let resolve = |projection: &UnresolvedAssociatedType, mapping: &ParamMapping| {
        Type::from(projection.clone())
            .substitute_params(SubstitutionContext::new(
                ctx,
                mapping,
                knowns,
                ErrorLevel::Minimal,
            ))
            .ok()
            .filter(|resolved| !resolved.is_associated_type())
    };
    for (projection, value, _) in associated_type_bounds() {
        if !value
            .all_inner_types()
            .any(|inner| unmapped.contains(inner))
        {
            continue;
        }
        let Some(resolved) = resolve(projection, mapping) else {
            continue;
        };
        let point = InferenceTypePoint {
            expected: resolved,
            provided: value.clone(),
        };
        let Ok(inferred) = infer_params(&[point.into()], error_level) else {
            continue;
        };
        for (from, to) in inferred.types() {
            if let Some(index) = unmapped.iter().position(|param| param == from) {
                unmapped.remove(index);
                mapping.insert_type_mapping(from.clone(), to.clone());
            }
        }
    }

    if !ctx.strict_bounds() || !unmapped.is_empty() {
        return Ok(());
    }
    let undecided = |type_: &Type| {
        type_.has_unknowns()
            || type_
                .all_inner_types()
                .any(|inner| inner.is_associated_type())
    };
    for (projection, value, span) in associated_type_bounds() {
        let Some(resolved) = resolve(projection, mapping) else {
            continue;
        };
        let ctx = SubstitutionContext::new(ctx, mapping, knowns, ErrorLevel::Minimal);
        let Ok(value) = value.substitute_params(ctx) else {
            continue;
        };
        if undecided(&resolved) || undecided(&value) || resolved == value {
            continue;
        }
        bail!(Error::new(
            ErrorId::TraitBoundNotSatisfied,
            span,
            format!(
                "type mismatch resolving associated type: expected `{value}`, found `{resolved}`"
            ),
            "associated type bound not satisfied",
            error_level,
        ));
    }
    Ok(())
}

pub fn infer_params(points: &[InferencePoint], error_level: ErrorLevel) -> Result<ParamMapping> {
    tracing::trace!("infer_generic_params: {points:?}");
    let mut inferred = ParamMapping::new();
    for point in points {
        match point {
            InferencePoint::Type(point) => {
                infer_params_from_type_point(
                    &point.expected,
                    &point.provided,
                    &mut inferred,
                    error_level,
                )?;
            }
            InferencePoint::Param(point) => {
                infer_params_from_param_point(
                    &point.expected,
                    &point.provided,
                    &mut inferred,
                    error_level,
                )?;
            }
        }
    }
    tracing::trace!("infer_generic_params inferred: {inferred:?}");
    Ok(inferred)
}

fn infer_params_from_param_point(
    expected: &ParameterValue,
    provided: &ParameterValue,
    out: &mut ParamMapping,
    error_level: ErrorLevel,
) -> Result<()> {
    if expected == provided {
        return Ok(());
    }
    match (expected, provided) {
        (ParameterValue::Type(expected), ParameterValue::Type(provided)) => {
            infer_params_from_type_point(expected, provided, out, error_level)
        }
        (ParameterValue::Const(_), ParameterValue::Type(_))
        | (ParameterValue::Type(_), ParameterValue::Const(_)) => {
            bail!(Error::new_spanless(
                ErrorId::TypeMismatch,
                "parameter kind mismatch",
                error_level,
            ));
        }
        (ParameterValue::Const(expected), ParameterValue::Const(provided)) => {
            match (expected, provided) {
                (
                    ConstParameterValue::Integer(expected),
                    ConstParameterValue::Integer(provided),
                ) => {
                    bail!(Error::new_spanless(
                        ErrorId::TypeMismatch,
                        format!(
                            "const parameter mismatch: expected `{}`, provided `{}`",
                            expected, provided
                        ),
                        error_level,
                    ));
                }
                (_, ConstParameterValue::Param(provided)) => {
                    infer_params_from_const_param_and_other(provided, expected, out, error_level)
                }
                (ConstParameterValue::Param(expected), _) => {
                    infer_params_from_const_param_and_other(expected, provided, out, error_level)
                }
                _ => Ok(()),
            }
        }
    }
}

fn infer_params_from_type_point(
    expected: &Type,
    provided: &Type,
    out: &mut ParamMapping,
    error_level: ErrorLevel,
) -> Result<()> {
    if expected == provided {
        return Ok(());
    }

    match (expected, provided) {
        (expected, Type::Parameter(provided_param)) => {
            infer_params_from_type_param_and_other(provided_param, expected, out, error_level)?;
        }
        (Type::Parameter(expected_param), provided) => {
            infer_params_from_type_param_and_other(expected_param, provided, out, error_level)?;
        }
        (Type::Tuple(expected), Type::Tuple(provided)) => {
            if expected.fields().len() == provided.fields().len() {
                for (expected, provided) in expected.fields().iter().zip(provided.fields()) {
                    infer_params_from_type_point(expected, provided, out, error_level)?;
                }
            }
        }
        (Type::Slice(expected), Type::Slice(provided)) => {
            infer_params_from_type_point(expected.item(), provided.item(), out, error_level)?;
        }
        (Type::Ref(expected), Type::Ref(provided))
            if expected.is_mutable() == provided.is_mutable() =>
        {
            infer_params_from_type_point(expected.target(), provided.target(), out, error_level)?;
        }
        (Type::Pointer(expected), Type::Pointer(provided))
            if expected.is_mutable() == provided.is_mutable() =>
        {
            infer_params_from_type_point(expected.target(), provided.target(), out, error_level)?;
        }
        (Type::Array(expected), Type::Array(provided)) => {
            infer_params_from_type_point(expected.item(), provided.item(), out, error_level)?;
            infer_params_from_param_point(
                &ParameterValue::Const(expected.length().clone()),
                &ParameterValue::Const(provided.length().clone()),
                out,
                error_level,
            )?;
        }
        (Type::Enum(expected), Type::Enum(provided)) => {
            if expected.enum_scope_path() == provided.enum_scope_path()
                && expected.params().len() == provided.params().len()
            {
                for (expected, provided) in expected.params().iter().zip(provided.params()) {
                    infer_params_from_param_point(expected, provided, out, error_level)?;
                }
            }
        }
        (Type::Struct(expected), Type::Struct(provided)) => {
            if expected.struct_scope_path() == provided.struct_scope_path()
                && expected.params().len() == provided.params().len()
            {
                for (expected, provided) in expected.params().iter().zip(provided.params()) {
                    infer_params_from_param_point(expected, provided, out, error_level)?;
                }
            }
        }
        (Type::Union(expected), Type::Union(provided)) => {
            if expected.union_scope_path() == provided.union_scope_path()
                && expected.params().len() == provided.params().len()
            {
                for (expected, provided) in expected.params().iter().zip(provided.params()) {
                    infer_params_from_param_point(expected, provided, out, error_level)?;
                }
            }
        }
        _ => {}
    }
    Ok(())
}

fn infer_params_from_type_param_and_other(
    param: &TypeParameter,
    other: &Type,
    out: &mut ParamMapping,
    error_level: ErrorLevel,
) -> Result<()> {
    match out.types_mut().entry(Type::Parameter(param.clone())) {
        indexmap::map::Entry::Vacant(entry) => {
            entry.insert(other.clone());
        }
        indexmap::map::Entry::Occupied(mut entry) => {
            // A plain inference variable is the least amount of information, and a concrete
            // type takes precedence over it rather than conflicting with it.
            //
            // A parameter does not take precedence over an inference variable. Otherwise,
            // it would admit `impl<F: FnPtr> Ord for F` as a candidate
            // for every `Self`, its bound deferred for as long as `F` is not a type.
            if entry.get() != other {
                if other.is_inference_variable() && !entry.get().has_params() {
                    // The answer already here stands.
                } else if entry.get().is_inference_variable() && !other.has_params() {
                    entry.insert(other.clone());
                } else {
                    bail!(Error::new_spanless(
                        ErrorId::TypeMismatch,
                        format!(
                            "type mismatch: expected `{}`, provided `{}`",
                            entry.get(),
                            other
                        ),
                        error_level,
                    ));
                }
            }
        }
    }

    Ok(())
}

fn infer_params_from_const_param_and_other(
    param: &ConstParameter,
    other: &ConstParameterValue,
    out: &mut ParamMapping,
    error_level: ErrorLevel,
) -> Result<()> {
    match out.consts_mut().entry(param.clone().into()) {
        indexmap::map::Entry::Vacant(entry) => {
            entry.insert(other.clone());
        }
        indexmap::map::Entry::Occupied(entry) => {
            if entry.get() != other {
                bail!(Error::new_spanless(
                    ErrorId::TypeMismatch,
                    format!(
                        "const parameter mismatch: expected `{}`, provided `{}`",
                        entry.get(),
                        other
                    ),
                    error_level,
                ));
            }
        }
    }

    Ok(())
}
