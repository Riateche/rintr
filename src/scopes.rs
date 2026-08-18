use {
    crate::{
        CORE_PACKAGE_ID,
        analysis::{insert_unknowns_mapping, type_substitutions},
        bail,
        binding::BindingFrames,
        context::InterpreterContext,
        definitions::{
            Bounds, EnumItem, ImplItem, ImplItemDefinition, InherentImpl, MethodDefinition,
            ResolvedTraitImpl, StructItem, TraitImpl, TraitInstance, TraitItem, TraitItemItem,
            TraitPath, TypeParameter,
        },
        ensure,
        error::{Context, Error, ErrorDetail, ErrorId, ErrorLevel, Result, unsupported},
        namespace::NamespaceKind,
        package::Package,
        package_config::PackageDependencyConfig,
        package_id::{LANGUAGE_PRELUDE_PACKAGE_ID, PackageId},
        scope::{Scope, ScopeKind},
        scope_path::{ScopePath, ScopePathComponent},
        scope_walker::ScopeWalker,
        type_::{SEARCHABLE_PLACEHOLDER, Type},
        type_inference::{InferencePoint, infer_generic_params},
    },
    derive_more::From,
    indexmap::IndexMap,
    proc_macro2::Span,
    std::{
        collections::{BTreeMap, HashSet},
        fmt::Display,
        iter::once,
    },
    syn::{Ident, spanned::Spanned},
};

#[derive(Debug, Default)]
pub struct Scopes(IndexMap<PackageId, Package>);

#[derive(Debug, Clone, From)]
enum AssociatedItem {
    Impl(ImplItem),
    Trait(TraitInstance, TraitItemItem),
}

impl AssociatedItem {
    fn namespace(&self) -> NamespaceKind {
        match self {
            AssociatedItem::Impl(item) => item.namespace(),
            AssociatedItem::Trait(_, item) => item.kind.namespace(),
        }
    }

    fn resolved(
        &self,
        context: &InterpreterContext,
        span: &Span,
        error_level: ErrorLevel,
    ) -> Result<ImplItemDefinition> {
        match self {
            AssociatedItem::Impl(item) => item.resolved(context, error_level),
            AssociatedItem::Trait(trait_, item) => {
                let trait_definition = trait_.definition(context, span, error_level)?;
                trait_definition.item(&item.ident).cloned()
            }
        }
    }

    #[expect(dead_code)]
    fn impl_generics(&self) -> &[TypeParameter] {
        match self {
            AssociatedItem::Impl(item) => item.impl_generics(),
            AssociatedItem::Trait(trait_, _item) => trait_.trait_.all_generics(),
        }
    }
}

impl Scopes {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn get(&self, path: &ScopePath) -> Result<&Scope> {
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

    pub fn get_mut(&mut self, path: &ScopePath) -> Result<&mut Scope> {
        let mut scope = self
            .0
            .get_mut(path.package_id())
            .with_context(ErrorLevel::Detailed, || {
                format!("unknown package id: {:?}", path.package_id())
            })?
            .root_scope_mut();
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

    pub fn add_package(&mut self, package: Package) -> Result<()> {
        let entry = self.0.entry(package.id().clone());
        let indexmap::map::Entry::Vacant(entry) = entry else {
            bail!(
                ErrorLevel::Detailed,
                format!("package {:?} already exists", package.id())
            );
        };
        entry.insert(package);
        Ok(())
    }

    pub fn has_package(&self, package_id: &PackageId) -> bool {
        self.0.contains_key(package_id)
    }

    pub fn package(&self, package_id: &PackageId) -> Result<&Package> {
        self.0
            .get(package_id)
            .with_context(ErrorLevel::Detailed, || {
                format!("unknown package id: {package_id:?}")
            })
    }

    pub fn remove_package(&mut self, package_id: &PackageId) -> Result<()> {
        if !self.has_package(package_id) {
            bail!(
                ErrorLevel::Detailed,
                format!("package not found: {}", package_id.display())
            );
        }
        if self.0.values().any(|p| p.depends_on(package_id)) {
            bail!(
                ErrorLevel::Detailed,
                format!(
                    "cannot remove package {} because other packages depend on it",
                    package_id.display()
                )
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
        let package = self
            .0
            .get_mut(dependant)
            .with_context(ErrorLevel::Detailed, || {
                format!("unknown package id: {dependant:?}")
            })?;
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

    pub fn add_scope(
        &mut self,
        parent_scope_path: &ScopePath,
        path_component: ScopePathComponent,
        span: &impl Spanned,
    ) -> Result<ScopePath> {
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
                let ident = ident.context(
                    ErrorLevel::Detailed,
                    "attempted to create duplicate unnamed scope",
                )?;
                let error = Error::new_without_snippet(
                    ErrorId::DuplicateName,
                    span,
                    format!("the name `{}` is defined multiple times", ident),
                    ErrorLevel::Detailed,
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
        let package = self
            .0
            .get_mut(package_id)
            .with_context(ErrorLevel::Detailed, || {
                format!("unknown package id: {package_id:?}")
            })?;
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
        let package = self
            .0
            .get_mut(package_id)
            .with_context(ErrorLevel::Detailed, || {
                format!("unknown package id: {package_id:?}")
            })?;
        package.add_impl(item)
    }

    pub fn add_trait_impl(&mut self, package_id: &PackageId, trait_impl: TraitImpl) -> Result<()> {
        let package = self
            .0
            .get_mut(package_id)
            .with_context(ErrorLevel::Detailed, || {
                format!("unknown package id: {package_id:?}")
            })?;
        package.add_trait_impl(trait_impl)
    }

    pub fn trait_item(&self, trait_path: &TraitPath) -> Result<&TraitItem> {
        self.get(&trait_path.parent_scope_path)?
            .type_namespace
            .get(&trait_path.ident)
            .context(ErrorLevel::Detailed, "invalid trait path: item not found")?
            .kind
            .as_trait()
            .context(ErrorLevel::Detailed, "invalid trait path: not a trait")
    }

    fn check_associated_item(
        &self,
        query: AssociatedItemQuery<'_>,
        item: AssociatedItem,
    ) -> Result<ImplItemDefinition> {
        let AssociatedItemQuery {
            ctx,
            self_type,
            ident,
            only_methods_with_receiver,
            only_in_scope: _,
            from_scope_path,
            binding_frames: _,
            namespace,
            error_level,
        } = query;

        if let AssociatedItem::Impl(ImplItem::Inherent(item)) = &item {
            match item.visibility() {
                Ok(visibility) => {
                    if !visibility.is_visible_in(from_scope_path) {
                        bail!(Error::new(
                            ErrorId::PrivateItem,
                            ident.span(),
                            format!("{} is private", item.description_for_error()),
                            "private item",
                            error_level,
                        ));
                    }
                }
                Err(err) => return Err(err.clone()),
            }
        }

        if let Some(namespace) = namespace {
            if namespace != item.namespace() {
                match namespace {
                    NamespaceKind::Type => bail!(ErrorLevel::Detailed, "this is not a type"),
                    NamespaceKind::Value => bail!(ErrorLevel::Detailed, "this is not a value"),
                    NamespaceKind::Macro => bail!(ErrorLevel::Detailed, "this is not a macro"),
                };
            }
        }

        let resolved_item = item.resolved(ctx, ident.span(), error_level)?;
        if only_methods_with_receiver {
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

        let item_self_or_receiver_type = if only_methods_with_receiver {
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

        let type_matches = if only_methods_with_receiver {
            item_self_or_receiver_type.is_equal_or_ref_to(self_type)
        } else {
            &item_self_or_receiver_type == self_type
        };

        if type_matches {
            return Ok(resolved_item);
        }

        if let (Type::GenericParameter(_), Type::GenericParameter(_)) =
            (self_type, &item_self_or_receiver_type)
        {
            let m = resolved_item.substitute_params(
                ctx,
                resolved_item.ident().span(),
                &once((item_self_or_receiver_type.clone(), self_type.clone())).collect(),
                error_level,
            )?;
            return Ok(m);
        }

        // not supported for type yet
        if !resolved_item.is_type() {
            let method_mapping =
                insert_unknowns_mapping(resolved_item.impl_or_trait_params()?, &[], &mut 0);
            let method_unknown_type = item_self_or_receiver_type.substitute_params(
                ctx,
                resolved_item.ident().span(),
                &method_mapping,
                error_level,
            )?;
            let mut self_mapping = IndexMap::new();
            match self_type {
                Type::Struct(self_type) => {
                    self_mapping = insert_unknowns_mapping(
                        self_type
                            .struct_definition(ctx, ident.span(), error_level)?
                            .type_params(),
                        &[],
                        &mut 0,
                    );
                }
                Type::Enum(self_type) => {
                    self_mapping = insert_unknowns_mapping(
                        self_type
                            .enum_definition(ctx, ident.span(), error_level)?
                            .type_params(),
                        &[],
                        &mut 0,
                    );
                }
                _ => {}
            }
            let self_unknown_type = self_type.substitute_params(
                ctx,
                resolved_item.ident().span(),
                &self_mapping,
                error_level,
            )?;
            for method_unknown_type in [
                method_unknown_type.clone(),
                Type::new_ref(method_unknown_type),
            ] {
                if type_substitutions(&method_unknown_type, &self_unknown_type).is_some() {
                    return Ok(resolved_item);
                }
                if let Some(mapping) = type_substitutions(&self_unknown_type, &method_unknown_type)
                {
                    return resolved_item.substitute_params(
                        ctx,
                        resolved_item.ident().span(),
                        &mapping.into_iter().collect(),
                        error_level,
                    );
                }
            }
        }

        if resolved_item.is_method() && only_methods_with_receiver {
            bail!(
                ErrorLevel::Detailed,
                format!(
                    "this method can be called on a value of type `{}`, not `{}`",
                    item_self_or_receiver_type, self_type
                )
            );
        } else {
            bail!(
                ErrorLevel::Detailed,
                format!(
                    "this item is only available on type `{}`, not `{}`",
                    item_self_or_receiver_type, self_type
                )
            );
        }

        /*
        if item.impl_generics().is_empty() {

        }

        let mapping = infer_generic_params(
            &[InferencePoint {
                expected_type: self_type.clone(),
                provided_type: item_self_or_receiver_type.clone(),
                span: resolved_item.ident().span().clone(),
            }],
            error_level,
        )
        .map_err(|_err| {
            if only_methods_with_receiver {
                Error::new_spanless(
                    ErrorId::Internal,
                    format!(
                        "this method can be called on a value of type `{}`, not `{}` \
                        (cannot infer type)",
                        item_self_or_receiver_type, self_type
                    ),
                    error_level,
                )
            } else {
                Error::new_spanless(
                    ErrorId::Internal,
                    format!(
                        "this item is available for type `{}`, not `{}` (cannot infer type)",
                        item_self_or_receiver_type, self_type
                    ),
                    error_level,
                )
            }
        })?;

        let item = match item {
            AssociatedItem::Impl(item) => match item {
                ImplItem::Inherent(item) => item
                    .impl_()
                    .resolved(ctx, error_level)?
                    .substitute_params(ctx, ident.span(), &mapping, error_level)?
                    .item(item.ident())?
                    .clone(),
                ImplItem::Trait(item) => item
                    .trait_impl()
                    .resolved(ctx, error_level)?
                    .substitute_params(ctx, ident.span(), &mapping, error_level)?
                    .item(item.ident())?
                    .clone(),
            },
            AssociatedItem::Trait(trait_, item) => trait_
                .trait_
                .definition(ctx, error_level)?
                .substitute_params(ctx, ident.span(), &mapping, error_level)?
                .item(&item.ident)?
                .clone(),
        };

        let item_self_or_receiver_type = if only_methods_with_receiver {
            item.as_method()
                .context(ErrorLevel::Detailed, "this is not a method")?
                .arguments()
                .first()
                .context(ErrorLevel::Detailed, "missing receiver arg")?
                .clone()
        } else {
            match &item {
                ImplItemDefinition::Method(definition) => definition.self_type().clone(),
                ImplItemDefinition::Const(definition) => definition
                    .self_type()
                    .cloned()
                    .context(ErrorLevel::Detailed, "missing self type for impl const")?,
                ImplItemDefinition::Type(definition) => definition.self_type().clone(),
            }
        };

        let type_matches = if only_methods_with_receiver {
            item_self_or_receiver_type.is_equal_or_ref_to(self_type)
        } else {
            &item_self_or_receiver_type == self_type
        };

        if !type_matches {
            if item.is_method() {
                bail!(
                    ErrorLevel::Detailed,
                    format!(
                        "this method can be called on a value of type `{}`, not `{}`",
                        item_self_or_receiver_type, self_type
                    )
                );
            } else {
                bail!(
                    ErrorLevel::Detailed,
                    format!(
                        "this item is only available on type `{}`, not `{}`",
                        item_self_or_receiver_type, self_type
                    )
                );
            }
        }
        Ok(item)*/
    }

    pub fn associated_item(
        &self,
        mut query: AssociatedItemQuery<'_>,
    ) -> Result<ImplItemDefinition> {
        let AssociatedItemQuery {
            ctx,
            self_type,
            ident,
            only_methods_with_receiver: _,
            only_in_scope,
            from_scope_path,
            binding_frames,
            namespace: _,
            error_level,
        } = query;
        let receiver_owner_package = self_type.owner_package();
        let mut possible_packages = vec![receiver_owner_package];
        if receiver_owner_package == &*LANGUAGE_PRELUDE_PACKAGE_ID {
            possible_packages.push(&*CORE_PACKAGE_ID);
        }
        let self_type_as_searchable = self_type.to_searchable();
        let mut candidates = Vec::new();
        let mut error_details = Vec::new();
        for package_id in possible_packages {
            let package = self.0.get(package_id).with_context(error_level, || {
                format!("unknown package id: {package_id:?}")
            })?;
            let items = package
                .impls()
                .get(&(self_type_as_searchable.clone(), ident.to_string()))
                .into_iter()
                .flatten()
                .flat_map(|impl_| impl_.item(ident));

            for item in items {
                match self.check_associated_item(
                    query.reborrow(),
                    ImplItem::Inherent(item.clone()).into(),
                ) {
                    Ok(item) => {
                        candidates.push(item);
                    }
                    Err(err) => {
                        if error_level == ErrorLevel::Detailed {
                            error_details.push(ErrorDetail::new(
                                ErrorId::UnresolvedName,
                                item.ident(),
                                format!(
                                    "{} is unavailable: {}",
                                    item.description_for_error(),
                                    err.message(),
                                ),
                                None,
                                error_level,
                            ));
                            error_details.extend_from_slice(&err.details()[1..]);
                        }
                    }
                }
            }
        }
        #[allow(clippy::mutable_key_type)]
        let mut found_trait_impls = HashSet::new();

        // If there is an available inherent impl item, trait impls are never resolved
        // (even if they are in scope).
        if candidates.is_empty() {
            let bounds = if let Some(binding_frames) = binding_frames {
                binding_frames
                    .iter()
                    .rev()
                    .find(|frame| !frame.kind().is_transparent())
                    .context(error_level, "missing non-transparent frame")?
                    .bounds()
                    .clone()
            } else {
                self.bounds(from_scope_path)?
            };

            let items = bounds.trait_impls(self_type).into_iter().flat_map(|impl_| {
                impl_
                    .trait_
                    .items()
                    .iter()
                    .find(|item| &item.ident == ident)
                    .map(|item| (impl_.clone(), item.clone()))
            });

            for (trait_, item) in items {
                if !found_trait_impls.insert(trait_.clone()) {
                    continue;
                }
                match self.check_associated_item(
                    query.reborrow(),
                    AssociatedItem::Trait(trait_.clone(), item.clone()),
                ) {
                    Ok(found_item) => {
                        candidates.push(found_item);
                    }
                    Err(err) => {
                        if error_level == ErrorLevel::Detailed {
                            error_details.push(ErrorDetail::new(
                                ErrorId::UnresolvedName,
                                &item.ident,
                                format!(
                                    "{} from {} is unavailable: {}",
                                    item.description_for_error(),
                                    trait_.description_for_error(),
                                    err.message(),
                                ),
                                None,
                                error_level,
                            ));
                            error_details.extend_from_slice(&err.details()[1..]);
                        }
                    }
                }
            }
        }

        if candidates.is_empty() {
            for package in self.0.values() {
                let items = package
                    .trait_impls()
                    .get(&self_type_as_searchable)
                    .into_iter()
                    .chain(package.trait_impls().get(&*SEARCHABLE_PLACEHOLDER))
                    .flatten()
                    .flat_map(|impl_| impl_.item(ident));
                for item in items {
                    if !found_trait_impls.insert(item.trait_impl().trait_instance().clone()) {
                        continue;
                    }
                    match self.check_associated_item(
                        query.reborrow(),
                        ImplItem::Trait(item.clone()).into(),
                    ) {
                        Ok(found_item) => {
                            if only_in_scope
                                && !item
                                    .trait_impl()
                                    .trait_instance()
                                    .trait_
                                    .is_in_scope(ctx, from_scope_path)?
                            {
                                if error_level == ErrorLevel::Detailed {
                                    error_details.push(ErrorDetail::new(
                                        ErrorId::UnresolvedName,
                                        item.ident(),
                                        format!(
                                            "unavailable because trait `{}` is not in scope",
                                            item.trait_impl().trait_instance().trait_.ident()
                                        ),
                                        None,
                                        error_level,
                                    ));
                                }
                                continue;
                            }
                            candidates.push(found_item);
                        }
                        Err(err) => {
                            if error_level == ErrorLevel::Detailed {
                                error_details.push(ErrorDetail::new(
                                    ErrorId::UnresolvedName,
                                    item.ident(),
                                    format!(
                                        "{} from {} is unavailable: {}",
                                        item.description_for_error(),
                                        item.trait_impl().trait_instance().description_for_error(),
                                        err.message(),
                                    ),
                                    None,
                                    error_level,
                                ));
                                error_details.extend_from_slice(&err.details()[1..]);
                            }
                        }
                    }
                }
            }
        }

        if candidates.is_empty() {
            bail!(
                Error::new(
                    ErrorId::AssociatedItemNotFound,
                    &ident,
                    "associated item not found",
                    "unresolved name",
                    error_level,
                )
                .with_details(&error_details)
            );
        } else if candidates.len() > 1 {
            let mut error =
                unsupported(ident, "multiple impl items with the same name", error_level);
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
        ctx: &InterpreterContext,
        type_: &Type,
        trait_: TraitRequest<'_>,
        trait_impl: &TraitImpl,
        call_site: &Span,
        error_level: ErrorLevel,
    ) -> Result<ResolvedTraitImpl> {
        let trait_impl = trait_impl.resolved(ctx, error_level)?;
        if trait_impl.type_() == type_ && trait_.matches(trait_impl.trait_instance()) {
            return Ok(trait_impl);
        }

        if trait_impl.generics().params().is_empty() {
            if trait_impl.type_() != type_ {
                bail!(
                    error_level,
                    format!(
                        "this `impl` is for `{}`, not `{}`",
                        trait_impl.type_(),
                        type_
                    )
                );
            } else {
                bail!(
                    error_level,
                    format!(
                        "`{}` implements trait `{}`, not `{}`",
                        trait_impl.type_(),
                        trait_impl.trait_instance(),
                        trait_
                    )
                );
            }
        }
        let mut points = vec![InferencePoint {
            expected_type: type_.clone(),
            provided_type: trait_impl.type_().clone(),
            span: call_site.clone(),
        }];
        if let TraitRequest::Instance(trait_) = trait_ {
            for (expected, provided) in trait_
                .arguments
                .iter()
                .zip(&trait_impl.trait_instance().arguments)
            {
                points.push(InferencePoint {
                    expected_type: expected.clone(),
                    provided_type: provided.clone(),
                    span: call_site.clone(),
                });
            }
        }
        let mapping = infer_generic_params(&points, error_level).map_err(|_err| {
            Error::new_spanless(
                ErrorId::Internal,
                "this `impl` is not applicable (cannot infer generic params)",
                error_level,
            )
        })?;
        let trait_impl = trait_impl.substitute_params(ctx, call_site, &mapping, error_level)?;
        if trait_impl.type_() == type_ && trait_.matches(trait_impl.trait_instance()) {
            Ok(trait_impl)
        } else if trait_impl.type_() != type_ {
            bail!(
                error_level,
                format!(
                    "this `impl` is not applicable: type mismatch after substitution: looking for `{}`, got `{}`",
                    type_,
                    trait_impl.type_()
                )
            );
        } else {
            bail!(
                error_level,
                format!(
                    "this `impl` is not applicable: trait mismatch after substitution: looking for `{}`, got `{}`",
                    trait_,
                    trait_impl.trait_instance()
                )
            );
        }
    }

    pub fn trait_impls(
        &self,
        ctx: &InterpreterContext,
        type_: &Type,
        trait_: TraitRequest<'_>,
        call_site: &Span,
        error_level: ErrorLevel,
    ) -> Result<Vec<ResolvedTraitImpl>> {
        let mut package_ids = vec![type_.owner_package()];
        let trait_package_id = trait_.trait_path().parent_scope_path.package_id();
        if type_.owner_package() != trait_package_id {
            package_ids.push(trait_package_id);
        }
        let mut candidates = Vec::new();
        let mut error_details = Vec::new();
        for package_id in package_ids {
            let package = self.0.get(package_id).with_context(error_level, || {
                format!("unknown package id: {package_id:?}")
            })?;
            for impl_ in package
                .trait_impls()
                .get(&type_.to_searchable())
                .into_iter()
                .chain(package.trait_impls().get(&*SEARCHABLE_PLACEHOLDER))
                .flatten()
                .filter(|impl_| impl_.trait_instance().trait_.trait_path() == trait_.trait_path())
            {
                match self.check_trait_impl(ctx, type_, trait_, impl_, call_site, error_level) {
                    Ok(item) => {
                        candidates.push(item);
                    }
                    Err(err) => {
                        if error_level == ErrorLevel::Detailed {
                            error_details.extend_from_slice(err.details());
                        }
                    }
                }
            }
        }
        if !candidates.is_empty() {
            Ok(candidates)
        } else {
            bail!(
                Error::new(
                    ErrorId::MissingTraitImpl,
                    call_site,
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
    }

    pub fn trait_impl(
        &self,
        ctx: &InterpreterContext,
        type_: &Type,
        trait_: TraitRequest<'_>,
        call_site: &Span,
        error_level: ErrorLevel,
    ) -> Result<ResolvedTraitImpl> {
        let candidates = self.trait_impls(ctx, type_, trait_, call_site, error_level)?;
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

        candidates
            .into_iter()
            .next()
            .context(error_level, "unexpected empty vec")
    }

    pub fn trait_impls_for_type<'a>(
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

    pub fn struct_item(&self, struct_scope_path: &ScopePath) -> Result<&StructItem> {
        let Some((parent_path, ScopePathComponent::Type(ident))) = struct_scope_path.split_last()
        else {
            bail!(ErrorLevel::Detailed, "invalid struct path");
        };
        self.get(&parent_path)?
            .type_namespace
            .get(&ident)
            .context(ErrorLevel::Detailed, "invalid struct path (not found)")?
            .kind
            .as_struct()
            .context(ErrorLevel::Detailed, "invalid struct path (not a struct)")
    }

    pub fn enum_item(&self, enum_scope_path: &ScopePath) -> Result<&EnumItem> {
        let Some((parent_path, ScopePathComponent::Type(ident))) = enum_scope_path.split_last()
        else {
            bail!(ErrorLevel::Detailed, "invalid enum path");
        };
        self.get(&parent_path)?
            .type_namespace
            .get(&ident)
            .context(ErrorLevel::Detailed, "invalid enum path (not found)")?
            .kind
            .as_enum()
            .context(ErrorLevel::Detailed, "invalid enum path (not an enum)")
    }

    pub fn bounds(&self, scope_path: &ScopePath) -> Result<Bounds> {
        let mut walker = self.walker(scope_path.clone());
        let mut bounds = Bounds::empty();
        loop {
            let scope = walker.current()?;
            if let Some(new_bounds) = scope.bounds() {
                bounds.append(&new_bounds);
            }
            match scope.kind {
                ScopeKind::PackageRoot | ScopeKind::Module | ScopeKind::Impl | ScopeKind::Trait => {
                    break;
                }
                ScopeKind::Function | ScopeKind::Type => {
                    if !walker.go_to_parent() {
                        break;
                    }
                    let next_scope = walker.current()?;
                    if matches!(next_scope.kind, ScopeKind::Trait | ScopeKind::Impl)
                        && let Some(new_bounds) = next_scope.bounds()
                    {
                        bounds.append(&new_bounds);
                    }
                    break;
                }
                ScopeKind::Closure
                | ScopeKind::Block
                | ScopeKind::MatchArm
                | ScopeKind::ForLoop
                | ScopeKind::IfThen
                | ScopeKind::WhileLoop => {
                    if !walker.go_to_parent() {
                        break;
                    }
                }
            }
        }
        Ok(bounds)
    }
}

pub struct AssociatedItemQuery<'a> {
    pub ctx: &'a InterpreterContext,
    pub self_type: &'a Type,
    pub ident: &'a Ident,
    pub only_methods_with_receiver: bool,
    pub only_in_scope: bool,
    pub from_scope_path: &'a ScopePath,
    pub binding_frames: Option<&'a BindingFrames>,
    pub namespace: Option<NamespaceKind>,
    pub error_level: ErrorLevel,
}

impl<'a> AssociatedItemQuery<'a> {
    fn reborrow(&mut self) -> AssociatedItemQuery<'_> {
        AssociatedItemQuery {
            ctx: self.ctx,
            self_type: self.self_type,
            ident: self.ident,
            only_methods_with_receiver: self.only_methods_with_receiver,
            only_in_scope: self.only_in_scope,
            from_scope_path: self.from_scope_path,
            binding_frames: self.binding_frames,
            namespace: self.namespace,
            error_level: self.error_level,
        }
    }
}

#[derive(Debug, Clone, Copy, From)]
pub enum TraitRequest<'a> {
    Instance(&'a TraitInstance),
    Path(&'a TraitPath),
}

impl<'a> TraitRequest<'a> {
    fn trait_path(self) -> &'a TraitPath {
        match self {
            TraitRequest::Instance(trait_instance) => trait_instance.trait_.trait_path(),
            TraitRequest::Path(trait_path) => trait_path,
        }
    }

    fn matches(self, instance: &TraitInstance) -> bool {
        match self {
            TraitRequest::Instance(trait_instance) => trait_instance == instance,
            TraitRequest::Path(trait_path) => trait_path == instance.trait_.trait_path(),
        }
    }

    fn description_for_error(&self) -> String {
        match self {
            TraitRequest::Instance(trait_instance) => trait_instance.description_for_error(),
            TraitRequest::Path(trait_path) => format!("trait `{}`", trait_path),
        }
    }
}

impl Display for TraitRequest<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            TraitRequest::Instance(trait_instance) => write!(f, "{}", trait_instance),
            TraitRequest::Path(trait_path) => write!(f, "{}", trait_path),
        }
    }
}

pub fn find_matching_method(
    context: &InterpreterContext,
    from_scope_path: &ScopePath,
    binding_frames: Option<&BindingFrames>,
    receiver_type: &Type,
    method_name: &Ident,
    error_level: ErrorLevel,
) -> Result<MethodDefinition> {
    match find_matching_method_inner(
        context,
        from_scope_path,
        binding_frames,
        receiver_type,
        method_name,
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
                        binding_frames,
                        receiver_type,
                        method_name,
                        error_level,
                    ) else {
                        bail!(error_level, "same find operation should return None again");
                    };

                    if error.id() == ErrorId::AssociatedItemNotFound {
                        bail!(error.with_first_message(
                            format!(
                                "no method `{}` found for {} in the current scope",
                                method_name,
                                receiver_type.description_for_error()
                            ),
                            Some("unresolved name".into())
                        ));
                    } else {
                        bail!(error);
                    }
                }
            }
        }
    }
}

fn find_matching_method_inner(
    context: &InterpreterContext,
    from_scope_path: &ScopePath,
    binding_frames: Option<&BindingFrames>,
    receiver_type: &Type,
    method_name: &Ident,
    error_level: ErrorLevel,
) -> Result<MethodDefinition> {
    let item = context.scopes.associated_item(AssociatedItemQuery {
        ctx: context,
        self_type: receiver_type,
        ident: method_name,
        only_methods_with_receiver: true,
        only_in_scope: true,
        from_scope_path,
        binding_frames,
        namespace: None,
        error_level,
    })?;
    let method = match item {
        ImplItemDefinition::Method(method) => method,
        ImplItemDefinition::Const(_) => bail!(error_level, "requested method, got const"),
        ImplItemDefinition::Type(..) => bail!(error_level, "requested method, got type"),
    };
    Ok(method)
}
