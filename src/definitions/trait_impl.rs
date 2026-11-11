use {
    crate::{
        bail,
        cache::Partial,
        definitions::{
            Bound, ConstDefinition, ImplItemDefinition, ImplItemDefinitionOrError, ImplOrTraitInfo,
            Knowns, MethodDefinition, ParamMapping, Parameter, ParameterValue, Parameters,
            SubstitutionContext, TraitDefinition, TraitInstance, TraitPath,
            bounds::{Requirement, implied_bounds},
            impl_::{scoped_const_body, scoped_fn},
        },
        ensure,
        error::{Context, Error, ErrorId, ErrorLevel, Result, WithErrSpan},
        global_caches::TraitImplInstantiation,
        namespace::NamespaceKind,
        packages::{
            Definitions, InferenceParamPoint, InferencePoint, InferenceTypePoint, infer_params,
        },
        path_resolver::{PathContext, ResolutionContext},
        scope_path::{ScopePath, ScopePathComponent},
        scoped,
        type_::{Type, UnresolvedAssociatedType, syn_type_to_type},
    },
    serde::{Deserialize, Serialize},
    std::{
        hash::{Hash, Hasher},
        iter::once,
        sync::Arc,
    },
    syn::{Ident, spanned::Spanned},
};

/// Information about a trait impl item.
///
/// This is the representation used within `TraitImpl`,
/// so it doesn't store the impl within. If you need the impl object
/// along with the item info, use `TraitImplItem` instead.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TraitImplItemInfo {
    ident: Ident,
    kind: TraitImplItemKind,
    /// If true, this item is not declared within the impl, but
    /// is available through the default implementation provided by the trait.
    use_default: bool,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub enum TraitImplItemKind {
    Method { has_receiver_argument: bool },
    Const,
    Type,
}

impl TraitImplItemKind {
    #[must_use]
    #[expect(dead_code)]
    pub fn is_method(&self) -> bool {
        matches!(self, Self::Method { .. })
    }

    pub fn namespace(&self) -> NamespaceKind {
        match self {
            TraitImplItemKind::Method { .. } | TraitImplItemKind::Const => NamespaceKind::Value,
            TraitImplItemKind::Type => NamespaceKind::Type,
        }
    }
}

/// Information about a trait impl item and its parent impl.
#[derive(Debug, Clone)]
pub struct TraitImplItem {
    trait_impl: TraitImpl,
    ident: Ident,
    #[expect(dead_code)]
    use_default: bool,
    kind: TraitImplItemKind,
}

impl TraitImplItem {
    pub fn new(trait_impl: TraitImpl, info: TraitImplItemInfo) -> Self {
        Self {
            trait_impl,
            ident: info.ident,
            kind: info.kind,
            use_default: info.use_default,
        }
    }

    pub fn description_for_error(&self) -> String {
        match &self.kind {
            TraitImplItemKind::Method {
                has_receiver_argument,
            } => {
                if *has_receiver_argument {
                    format!("method `{}`", self.ident)
                } else {
                    format!("associated function `{}`", self.ident)
                }
            }
            TraitImplItemKind::Const => format!("associated const `{}`", self.ident),
            TraitImplItemKind::Type => format!("associated type `{}`", self.ident),
        }
    }

    pub fn trait_impl(&self) -> &TraitImpl {
        &self.trait_impl
    }

    pub fn ident(&self) -> &Ident {
        &self.ident
    }

    pub fn kind(&self) -> TraitImplItemKind {
        self.kind
    }
}

#[derive(derive_more::Debug, Serialize, Deserialize)]
struct TraitImplInner {
    impl_scope_path: Option<ScopePath>,
    /// Type parameters declared in `impl<...>`.
    params: Vec<Parameter>,
    /// Type on which the `impl` is defined.
    self_type: Type,
    /// Implemented trait and its generic parameters.
    trait_instance: TraitInstance,
    items: Vec<TraitImplItemInfo>,
    #[serde(with = "serde_rc")]
    #[debug(skip)]
    syn_item: Option<Arc<syn::ItemImpl>>,
    /// Scopes and bodies of the block's items, as built by scope initialization.
    ///
    /// `None` for a built-in impl, which has no syntax and so no bodies.
    #[serde(with = "serde_rc")]
    scoped_items: Option<Arc<scoped::AssociatedItems>>,
}

/// A trait implementation.
///
/// A `TraitImpl` is created and registered during impl registration phase.
/// It can be used later at execution stage to obtain a `ResolvedTraitImpl`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TraitImpl(#[serde(with = "serde_rc")] Arc<TraitImplInner>);

impl TraitImpl {
    pub fn parse(
        context: Definitions<'_>,
        impl_scope_path: &ScopePath,
        item: Arc<syn::ItemImpl>,
        scoped_items: Arc<scoped::AssociatedItems>,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        let type_params = context.item_graph.scope(impl_scope_path)?.params.clone();
        let self_type = syn_type_to_type(
            context,
            impl_scope_path,
            &item.self_ty,
            PathContext::Regular,
            // Self type should be parse-able without use of bounds.
            &Knowns::EMPTY,
            None,
            error_level,
        )?;
        let (trait_path, _for) = item
            .trait_
            .as_ref()
            .context(error_level, "expected trait impl")?;
        if item.modifiers.polarity.is_some() {
            bail!(error_level, "unsupported negative trait impl");
        }
        // TODO: provide trait impl bounds?
        let trait_instance = ResolutionContext {
            definitions: context,
            scope_path: impl_scope_path,
            knowns: &Knowns::EMPTY,
            error_level,
        }
        .resolve_path_as_trait(trait_path, &self_type, PathContext::Regular, None)?;

        let mut remaining_trait_items = trait_instance.trait_().items().to_vec();
        let mut items = Vec::new();
        for impl_item in &item.items {
            match impl_item {
                syn::ImplItem::Const(item) => {
                    if let Some(pos) = remaining_trait_items
                        .iter()
                        .position(|i| i.ident == item.ident)
                    {
                        remaining_trait_items.remove(pos);
                    } else {
                        // TODO: propagate trait impl parse errors to ui
                        bail!(
                            error_level,
                            "const `{}` is not a member of trait `{}`",
                            item.ident,
                            trait_instance.trait_().ident()
                        );
                    }
                    items.push(TraitImplItemInfo {
                        ident: item.ident.clone(),
                        use_default: false,
                        kind: TraitImplItemKind::Const,
                    });
                }
                syn::ImplItem::Fn(item) => {
                    if let Some(pos) = remaining_trait_items
                        .iter()
                        .position(|i| i.ident == item.sig.ident)
                    {
                        remaining_trait_items.remove(pos);
                    } else {
                        // TODO: propagate trait impl parse errors to ui
                        bail!(
                            error_level,
                            "method `{}` is not a member of trait `{}`",
                            item.sig.ident,
                            trait_instance.trait_().ident()
                        );
                    }
                    items.push(TraitImplItemInfo {
                        ident: item.sig.ident.clone(),
                        use_default: false,
                        kind: TraitImplItemKind::Method {
                            has_receiver_argument: matches!(
                                item.sig.inputs.first(),
                                Some(syn::FnArg::Receiver(_))
                            ),
                        },
                    });
                }
                syn::ImplItem::Type(item) => {
                    if let Some(pos) = remaining_trait_items
                        .iter()
                        .position(|i| i.ident == item.ident)
                    {
                        remaining_trait_items.remove(pos);
                    } else {
                        // TODO: propagate trait impl parse errors to ui
                        bail!(
                            error_level,
                            "const `{}` is not a member of trait `{}`",
                            item.ident,
                            trait_instance.trait_().ident()
                        );
                    }
                    items.push(TraitImplItemInfo {
                        ident: item.ident.clone(),
                        use_default: false,
                        kind: TraitImplItemKind::Type,
                    });
                }
                syn::ImplItem::Macro(_) => {}
                syn::ImplItem::Verbatim(_) => {}
                _ => {}
            }
        }

        let mut missing_items = Vec::new();
        for item in remaining_trait_items {
            if item.has_default {
                items.push(TraitImplItemInfo {
                    ident: item.ident,
                    use_default: true,
                    kind: item.kind.clone().into(),
                });
            } else {
                missing_items.push(item);
            }
        }

        if !missing_items.is_empty() {
            // TODO: propagate trait impl parse errors to ui
            bail!(
                error_level,
                "not all trait items implemented, missing: {:?}",
                missing_items
            );
        }

        Ok(Self(Arc::new(TraitImplInner {
            impl_scope_path: Some(impl_scope_path.clone()),
            params: type_params,
            self_type,
            trait_instance,
            syn_item: Some(item.clone()),
            scoped_items: Some(scoped_items),
            items,
        })))
    }

    pub fn resolved(
        &self,
        context: Definitions<'_>,
        error_level: ErrorLevel,
    ) -> Result<ResolvedTraitImpl> {
        tracing::trace!(
            "parse impl {} for {}",
            &self.0.trait_instance,
            &self.0.self_type
        );
        let path = self.scope_path(error_level)?;
        context
            .package_caches(path.package_id())?
            .trait_impls
            .get_or_compute_partial(
                path,
                || self.cyclic_definition_error(error_level),
                |partial| self.parse_resolved(partial, context, path, error_level),
            )
    }

    /// Resolve this impl and patch the memoized result in place.
    ///
    /// Used to install native implementations over `core`'s. `f` must not resolve anything.
    pub fn modify_resolved<R>(
        &self,
        context: Definitions<'_>,
        error_level: ErrorLevel,
        f: impl FnOnce(&mut ResolvedTraitImpl) -> Result<R>,
    ) -> Result<R> {
        let path = self.scope_path(error_level)?;
        context
            .package_caches(path.package_id())?
            .trait_impls
            .modify_partial(
                path,
                || self.cyclic_definition_error(error_level),
                |partial| self.parse_resolved(partial, context, path, error_level),
                f,
            )
    }

    fn cyclic_definition_error(&self, error_level: ErrorLevel) -> Error {
        let message = format!(
            "cannot resolve `impl {} for {}` because it depends on itself",
            self.0.trait_instance, self.0.self_type
        );
        match &self.0.syn_item {
            Some(item) => Error::new(
                ErrorId::CyclicDefinition,
                &item.impl_token,
                message,
                "cyclic definition",
                error_level,
            ),
            None => Error::new_spanless(ErrorId::CyclicDefinition, message, error_level),
        }
    }

    fn scope_path(&self, error_level: ErrorLevel) -> Result<&ScopePath> {
        self.0
            .impl_scope_path
            .as_ref()
            .context(error_level, "cannot resolve built-in trait impl")
    }

    fn parse_resolved(
        &self,
        partial: Partial<'_, ScopePath, ResolvedTraitImpl>,
        context: Definitions<'_>,
        impl_scope_path: &ScopePath,
        error_level: ErrorLevel,
    ) -> Result<ResolvedTraitImpl> {
        ResolvedTraitImpl::parse(
            partial,
            context,
            impl_scope_path,
            &self.0.trait_instance,
            &self.0.self_type,
            self.0
                .syn_item
                .as_ref()
                .context(error_level, "cannot resolve built-in trait impl")?
                .clone(),
            self.0
                .scoped_items
                .as_ref()
                .context(error_level, "cannot resolve built-in trait impl")?,
            error_level,
        )
    }

    pub fn self_type(&self) -> &Type {
        &self.0.self_type
    }

    pub fn impl_scope_path(&self) -> Option<&ScopePath> {
        self.0.impl_scope_path.as_ref()
    }

    pub fn trait_instance(&self) -> &TraitInstance {
        &self.0.trait_instance
    }

    pub fn trait_path(&self) -> &TraitPath {
        self.0.trait_instance.trait_().trait_path()
    }

    #[expect(dead_code)]
    pub fn items(&self) -> &[TraitImplItemInfo] {
        &self.0.items
    }

    #[expect(dead_code)]
    pub fn has_item(&self, ident: &Ident) -> bool {
        self.0.items.iter().any(|item| &item.ident == ident)
    }

    pub fn item(&self, ident: &Ident) -> Option<TraitImplItem> {
        self.0
            .items
            .iter()
            .find(|item| &item.ident == ident)
            .map(|item| TraitImplItem::new(self.clone(), item.clone()))
    }

    #[expect(dead_code)]
    pub fn has_method(&self, ident: &Ident) -> bool {
        self.0
            .items
            .iter()
            .any(|m| &m.ident == ident && matches!(m.kind, TraitImplItemKind::Method { .. }))
    }

    pub fn params(&self) -> &[Parameter] {
        &self.0.params
    }

    pub fn syn_item(&self) -> Option<&Arc<syn::ItemImpl>> {
        self.0.syn_item.as_ref()
    }
}

impl PartialEq for TraitImpl {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}
impl Eq for TraitImpl {}
impl Hash for TraitImpl {
    fn hash<H: Hasher>(&self, state: &mut H) {
        Arc::as_ptr(&self.0).hash(state);
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct AssociatedTypeDefinitionInner {
    ident: Ident,
    params: Parameters,
    knowns: Knowns,
    /// Parameters of the `impl` block or trait declaration this item belongs to, without
    /// their bounds.
    ///
    /// They are what lets the item be matched against a self type written with different
    /// parameters -- `<[T; N] as Index<I>>::Output` reached from the `IndexMut` impl next to
    /// it, say. Without them an associated type only matches an exactly equal self type.
    ///
    /// The bounds are dropped because matching only needs something to turn into inference
    /// variables: carrying them would have every substitution of an associated type re-verify
    /// the enclosing impl's `where` clause, which is the impl's own business.
    impl_or_trait_params: Parameters,
    /// Absent for trait item without default.
    /// Always present for trait impl items.
    type_: Option<Type>,
    self_type: Type,
    trait_: TraitInstance,
}

/// Function (not inside an `impl`) with resolved types.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AssociatedTypeDefinition(#[serde(with = "serde_rc")] Arc<AssociatedTypeDefinitionInner>);

impl PartialEq for AssociatedTypeDefinition {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}
impl Eq for AssociatedTypeDefinition {}
impl Hash for AssociatedTypeDefinition {
    fn hash<H: Hasher>(&self, state: &mut H) {
        Arc::as_ptr(&self.0).hash(state);
    }
}

pub struct AssociatedTypeParseInput<'a> {
    pub context: Definitions<'a>,
    pub self_type: &'a Type,
    pub trait_: &'a TraitInstance,
    /// Parameters of the enclosing `impl` block or trait declaration.
    pub impl_or_trait_params: &'a Parameters,
    pub impl_or_trait_knowns: &'a Knowns,
    /// What the written type is resolved under, when it differs from `impl_or_trait_knowns`.
    pub type_knowns: Option<&'a Knowns>,
    pub type_scope_path: &'a ScopePath,
    pub ident: &'a Ident,
    pub syn_type: Option<&'a syn::Type>,
    pub error_level: ErrorLevel,
}

impl AssociatedTypeDefinition {
    pub fn parse(input: AssociatedTypeParseInput<'_>) -> Result<Self> {
        let AssociatedTypeParseInput {
            context,
            self_type,
            trait_,
            impl_or_trait_params,
            impl_or_trait_knowns,
            type_knowns,
            type_scope_path,
            ident,
            syn_type,
            error_level,
        } = input;

        // Resolved before the type below, which needs them: a `type Item = <T as Tr>::X`
        // is written under this associated type's own bounds.
        let bounds = context.scope_bounds(type_scope_path, impl_or_trait_knowns, error_level)?;
        let knowns = bounds.to_knowns_with(impl_or_trait_knowns);
        let type_knowns = type_knowns.map(|type_knowns| bounds.to_knowns_with(type_knowns));
        let type_ = if let Some(syn_type) = syn_type {
            Some(syn_type_to_type(
                context,
                type_scope_path,
                syn_type,
                PathContext::Regular,
                type_knowns.as_ref().unwrap_or(&knowns),
                None,
                error_level,
            )?)
        } else {
            None
        };
        let params = context.item_graph.scope(type_scope_path)?.params.clone();
        let params = Parameters::new(params, bounds.clone());
        Ok(Self(Arc::new(AssociatedTypeDefinitionInner {
            ident: ident.clone(),
            params,
            impl_or_trait_params: impl_or_trait_params.clone(),
            type_,
            self_type: self_type.clone(),
            trait_: trait_.clone(),
            knowns,
        })))
    }

    pub fn ident(&self) -> &Ident {
        &self.0.ident
    }

    pub fn params(&self) -> &Parameters {
        &self.0.params
    }

    pub fn impl_or_trait_params(&self) -> &Parameters {
        &self.0.impl_or_trait_params
    }

    pub fn type_(&self) -> Option<&Type> {
        self.0.type_.as_ref()
    }

    pub fn type_or_unresolved(&self) -> Type {
        if let Some(type_) = self.type_() {
            type_.clone()
        } else {
            UnresolvedAssociatedType::new(
                self.self_type().clone(),
                self.trait_().clone(),
                self.ident().clone(),
            )
            .into()
        }
    }

    pub fn self_type(&self) -> &Type {
        &self.0.self_type
    }

    pub fn trait_(&self) -> &TraitInstance {
        &self.0.trait_
    }

    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        let impl_or_trait_params = self.0.impl_or_trait_params.substitute_params(context)?;
        let params = self.0.params.substitute_params(context)?;
        let knowns = self.0.knowns.substitute_params(context)?;
        // See `ResolvedTraitImpl::substitute_params`.
        let substitution_knowns = knowns.clone().with(context.knowns.clone());
        let context = context.with_knowns(&substitution_knowns);

        let inner = AssociatedTypeDefinitionInner {
            impl_or_trait_params,
            params,
            trait_: self.0.trait_.substitute_params(context)?,
            ident: self.0.ident.clone(),
            type_: self
                .0
                .type_
                .as_ref()
                .map(|t| t.substitute_params(context))
                .transpose()?,
            self_type: self.0.self_type.substitute_params(context)?,
            knowns,
        };
        Ok(Self(Arc::new(inner)))
    }
}

#[derive(derive_more::Debug, Clone, Serialize, Deserialize)]
struct ResolvedTraitImplInner {
    /// Which impl this is, so that its generic form can be found from any instantiation.
    impl_scope_path: ScopePath,
    type_: Type,
    trait_instance: TraitInstance,
    trait_: TraitDefinition,
    params: Parameters,
    // In trait impls, it's implicitly known that `Self` implements the trait.
    knowns: Knowns,
    items: Vec<ImplItemDefinitionOrError>,
    #[serde(with = "serde_rc")]
    #[debug(skip)]
    syn_item: Arc<syn::ItemImpl>,
    is_complete: bool,
}

/// A trait implementation with resolved types.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ResolvedTraitImpl(#[serde(with = "serde_rc")] Arc<ResolvedTraitImplInner>);

impl PartialEq for ResolvedTraitImpl {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}
impl Eq for ResolvedTraitImpl {}
impl Hash for ResolvedTraitImpl {
    fn hash<H: Hasher>(&self, state: &mut H) {
        Arc::as_ptr(&self.0).hash(state);
    }
}

impl ResolvedTraitImpl {
    #[allow(clippy::too_many_arguments)]
    fn parse(
        partial: Partial<'_, ScopePath, ResolvedTraitImpl>,
        context: Definitions<'_>,
        impl_scope_path: &ScopePath,
        trait_instance: &TraitInstance,
        self_type: &Type,
        syn_item: Arc<syn::ItemImpl>,
        scoped_items: &scoped::AssociatedItems,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        let params = context.item_graph.scope(impl_scope_path)?.params.clone();
        // Impls don't inherit knowns from outer items.
        let bounds = context.scope_bounds(impl_scope_path, &Knowns::EMPTY, error_level)?;
        let params = Parameters::new(params, bounds);
        let trait_parent_scope_path = trait_instance
            .trait_()
            .trait_path()
            .parent_scope_path
            .clone();
        let resolved_trait = context
            .item_graph
            .scope(&trait_parent_scope_path)?
            .type_namespace
            .get(trait_instance.trait_().ident())
            .context(error_level, "missing trait item")?
            .kind
            .as_trait()
            .context(error_level, "expected trait item")?
            .clone();

        let trait_definition = resolved_trait.definition(context, error_level)?;

        let mut knowns = params
            .bounds()
            .clone()
            .with_item_bounds(context, &Knowns::EMPTY, error_level)
            .into_knowns();
        // The types used in the impl's associated types are resolved without the bound
        // below: a shorthand such as `I::Item` in
        // `impl<I: Iterator> IntoIterator for I` names an item of `I`'s declared bounds, and
        // with `I: IntoIterator` it would be ambiguous. The definitions keep the full knowns.
        let type_knowns = knowns.clone();
        // The trait impl's items can assume that `self_type` implements the trait.
        knowns.add(Bound::Type {
            type_: self_type.clone(),
            requirements: vec![Requirement::Trait(trait_instance.clone())],
            span: syn_item.self_ty.span().clone().into_owned(),
        });

        // Resolving this impl's items can lead back to the impl, so publish a skeleton
        // first and fill it in as items are parsed.
        partial.publish(Self(Arc::new(ResolvedTraitImplInner {
            impl_scope_path: impl_scope_path.clone(),
            type_: self_type.clone(),
            trait_instance: trait_instance.clone(),
            trait_: trait_definition.clone(),
            params: params.clone(),
            knowns: knowns.clone(),
            items: Vec::new(),
            syn_item: syn_item.clone(),
            is_complete: false,
        })));

        let mut remaining_trait_items = trait_instance.trait_().items().to_vec();

        // First pass: types only.
        for item in &syn_item.items {
            if let syn::ImplItem::Type(item) = item {
                if let Some(pos) = remaining_trait_items
                    .iter()
                    .position(|i| i.ident == item.ident)
                {
                    remaining_trait_items.remove(pos);
                } else {
                    // TODO: propagate trait impl parse errors to ui
                    bail!(
                        error_level,
                        "associated type `{}` is not a member of trait `{}`",
                        item.ident,
                        trait_instance.trait_().ident()
                    );
                }

                let type_scope_path =
                    impl_scope_path.join(ScopePathComponent::Type(item.ident.clone()));
                // TODO: check conformance to trait
                let item = match AssociatedTypeDefinition::parse(AssociatedTypeParseInput {
                    context,
                    self_type,
                    trait_: trait_instance,
                    impl_or_trait_params: &params,
                    type_scope_path: &type_scope_path,
                    ident: &item.ident,
                    syn_type: Some(&item.ty),
                    error_level,
                    impl_or_trait_knowns: &knowns,
                    type_knowns: Some(&type_knowns),
                }) {
                    Ok(item) => ImplItemDefinition::Type(item).into(),
                    Err(error) => {
                        tracing::trace!(?error, "failed to parse impl associated type");
                        ImplItemDefinitionOrError::Error(item.ident.clone(), error)
                    }
                };
                partial.update(error_level, |impl_| {
                    Arc::make_mut(&mut impl_.0).items.push(item);
                    Ok(())
                })?;
            }
        }

        let mut missing_items = Vec::new();
        let mut mapping = ParamMapping::new();
        ensure!(
            trait_instance.trait_().all_params().len() == 1 + trait_instance.params().len(),
            error_level,
            "trait generics count mismatch"
        );
        let params_iter = trait_instance.trait_().all_params().iter();
        let param_values = once(ParameterValue::Type(self_type.clone()))
            .chain(trait_instance.params().iter().cloned());
        for (from, to) in params_iter.zip(param_values) {
            mapping.insert_param_mapping(from.clone(), to);
        }

        // Fill in default associated types.
        for item in &remaining_trait_items {
            if item.kind.is_type() {
                if item.has_default {
                    let item = trait_definition
                        .items()
                        .iter()
                        .find(|i| *i.ident() == item.ident && item.has_default)
                        .context(error_level, "missing default item in trait definition")?;
                    let item = match item
                        .substitute_params(SubstitutionContext::new(
                            context,
                            &mapping,
                            &knowns,
                            error_level,
                        ))
                        .or_err_span(&syn_item.impl_token.span)
                    {
                        Ok(item) => item.into(),
                        Err(err) => ImplItemDefinitionOrError::Error(item.ident().clone(), err),
                    };

                    partial.update(error_level, |impl_| {
                        Arc::make_mut(&mut impl_.0).items.push(item);
                        Ok(())
                    })?;
                } else {
                    missing_items.push(item.clone());
                }
            }
        }

        // Implementing the trait implies implementing its supertraits, and an item declared
        // on one of those is reachable through `Self::` just as it is in a `where` clause:
        // `IndexMut<Idx>: Index<Idx>` is what makes the `Self::Output` in
        // `fn index_mut(&mut self, index: I) -> &mut Self::Output` name `Index::Output`.
        //
        // Elaborated only here, with this impl's associated types already in place, because
        // a supertrait may name one of them -- `Try: FromResidual<Self::Residual>` does, and
        // resolving it any earlier asks for the impl that is being parsed.
        let knowns = match implied_bounds(context, self_type, trait_instance, &knowns, error_level)
        {
            Ok(implied) => knowns.with(implied.without_unresolved_projections().into_knowns()),
            // The impl's own items are what matter here; a supertrait that cannot be worked
            // out just stays unknown, as it did before it was asked for at all.
            Err(error) => {
                tracing::trace!(?error, "failed to elaborate supertraits of a trait impl");
                knowns
            }
        };
        partial.update(error_level, |impl_| {
            Arc::make_mut(&mut impl_.0).knowns = knowns.clone();
            Ok(())
        })?;

        let impl_info = ImplOrTraitInfo {
            self_type,
            trait_instance: Some(trait_instance),
            params: &params,
            knowns: &knowns,
        };
        // Second pass: methods and consts.
        for item in &syn_item.items {
            match item {
                syn::ImplItem::Fn(item) => {
                    if let Some(pos) = remaining_trait_items
                        .iter()
                        .position(|i| i.ident == item.sig.ident)
                    {
                        remaining_trait_items.remove(pos);
                    } else {
                        // TODO: propagate trait impl parse errors to ui
                        bail!(
                            error_level,
                            "method `{}` is not a member of trait `{}`",
                            item.sig.ident,
                            trait_instance.trait_().ident()
                        );
                    }

                    // TODO: check conformance to trait
                    let item = match MethodDefinition::parse(
                        context,
                        &impl_info,
                        Arc::new(item.clone()),
                        scoped_fn(scoped_items, &item.sig.ident, error_level)?,
                        error_level,
                    ) {
                        Ok(method) => ImplItemDefinition::Method(method).into(),
                        Err(error) => {
                            tracing::trace!(?error, "failed to parse trait impl method");
                            ImplItemDefinitionOrError::Error(item.sig.ident.clone(), error)
                        }
                    };
                    partial.update(error_level, |impl_| {
                        Arc::make_mut(&mut impl_.0).items.push(item);
                        Ok(())
                    })?;
                }
                syn::ImplItem::Const(item) => {
                    if let Some(pos) = remaining_trait_items
                        .iter()
                        .position(|i| i.ident == item.ident)
                    {
                        remaining_trait_items.remove(pos);
                    } else {
                        // TODO: propagate trait impl parse errors to ui
                        bail!(
                            error_level,
                            "const `{}` is not a member of trait `{}`",
                            item.ident,
                            trait_instance.trait_().ident()
                        );
                    }

                    // TODO: check conformance to trait
                    let item = match ConstDefinition::parse_in_impl(
                        context,
                        impl_scope_path,
                        &impl_info,
                        item,
                        scoped_const_body(scoped_items, &item.ident, error_level)?,
                        error_level,
                    ) {
                        Ok(const_) => ImplItemDefinition::Const(const_).into(),
                        Err(error) => {
                            tracing::trace!(?error, "failed to parse impl const");
                            ImplItemDefinitionOrError::Error(item.ident.clone(), error)
                        }
                    };
                    partial.update(error_level, |impl_| {
                        Arc::make_mut(&mut impl_.0).items.push(item);
                        Ok(())
                    })?;
                }
                syn::ImplItem::Type(_) => {}
                // Other items are not supported for trait impls yet
                _ => {}
            }
        }

        // Fill in default methods and consts.
        for item in remaining_trait_items {
            if !item.kind.is_type() {
                if item.has_default {
                    let item = trait_definition
                        .items()
                        .iter()
                        .find(|i| *i.ident() == item.ident && item.has_default)
                        .context(error_level, "missing default item in trait definition")?;
                    let mut item = match item
                        .substitute_params(SubstitutionContext::new(
                            context,
                            &mapping,
                            &knowns,
                            error_level,
                        ))
                        .or_err_span(&syn_item.impl_token.span)
                    {
                        Ok(item) => item.into(),
                        Err(err) => ImplItemDefinitionOrError::Error(item.ident().clone(), err),
                    };
                    if let ImplItemDefinitionOrError::Definition(item) = &mut item {
                        item.append_bounds(params.bounds())?;
                    }
                    partial.update(error_level, |impl_| {
                        Arc::make_mut(&mut impl_.0).items.push(item);
                        Ok(())
                    })?;
                } else {
                    missing_items.push(item);
                }
            }
        }

        if !missing_items.is_empty() {
            // TODO: propagate trait impl parse errors to ui
            bail!(
                error_level,
                "not all trait items implemented, missing: {:?}",
                missing_items
            );
        }

        let mut complete = None;
        partial.update(error_level, |impl_| {
            Arc::make_mut(&mut impl_.0).is_complete = true;
            complete = Some(impl_.clone());
            Ok(())
        })?;
        complete.context(error_level, "missing trait impl")
    }

    pub fn type_(&self) -> &Type {
        &self.0.type_
    }

    #[expect(dead_code)]
    pub fn trait_(&self) -> &TraitDefinition {
        &self.0.trait_
    }

    pub fn trait_instance(&self) -> &TraitInstance {
        &self.0.trait_instance
    }

    pub fn generics(&self) -> &Parameters {
        &self.0.params
    }

    pub fn item(&self, ident: &Ident) -> Result<&ImplItemDefinition> {
        self.0
            .items
            .iter()
            .find(|item| item.ident() == ident)
            .context(ErrorLevel::Detailed, "item not found by name in trait impl")?
            .to_result()
    }

    /// Create a clone of this `impl` with all types within
    /// substituted according to `context.mapping`.
    ///
    /// Returns an error if the substitution definitely violates a bound
    /// on the `impl`'s type parameters.
    ///
    /// Substituting an item verifies the item's bounds, and proving one of those can ask for
    /// this very instantiation right back: instantiating `Iterator for Iter<u32>` substitutes
    /// `rev`, whose `Self: DoubleEndedIterator` leads to `DoubleEndedIterator for Iter<u32>`,
    /// whose own items need `Iterator for Iter<u32>` again. What that request gets is the
    /// skeleton published through `partial` -- the impl with its self type, trait instance,
    /// parameters and knowns in place, and its items still missing. It is the same device
    /// [`TraitImpl::parse_resolved`] uses for the generic form.
    pub fn substitute_params(
        &self,
        context: SubstitutionContext<'_>,
        partial: Option<Partial<'_, TraitImplInstantiation, ResolvedTraitImpl>>,
    ) -> Result<ResolvedTraitImpl> {
        if context.mapping.is_empty() && self.0.params.params().is_empty() {
            return Ok(self.clone());
        }

        let params = self.0.params.substitute_params(context)?;
        let knowns = self.0.knowns.substitute_params(context)?;
        // The items are substituted knowing what the caller does: a blanket
        // `impl<I: Iterator> IntoIterator for I` taken for `Cloned<J>` resolves its `Item` to
        // `<Cloned<J> as Iterator>::Item`, and only the caller's `J: Iterator<Item = &U>`
        // decides the `T` of `Cloned`'s impl. The impl keeps its own knowns.
        let substitution_knowns = knowns.clone().with(context.knowns.clone());
        let context = context.with_knowns(&substitution_knowns);

        let new_self_type = self.0.type_.substitute_params(context)?;
        let new_trait_instance = self.0.trait_instance.substitute_params(context)?;

        let mut inner = ResolvedTraitImplInner {
            impl_scope_path: self.0.impl_scope_path.clone(),
            type_: new_self_type,
            trait_instance: new_trait_instance,
            trait_: self.0.trait_.clone(),
            params,
            knowns: knowns.clone(),
            items: Vec::new(),
            syn_item: self.0.syn_item.clone(),
            is_complete: false,
        };
        if let Some(partial) = &partial {
            partial.publish(Self(Arc::new(inner.clone())));
        }

        for item in &self.0.items {
            let new_item: ImplItemDefinitionOrError = match item {
                ImplItemDefinitionOrError::Definition(item) => {
                    // `trait_default_to_concrete` would cause infinite recursion and
                    // is pointless here anyway.
                    match item.substitute_params_only(context) {
                        Ok(item) => item.into(),
                        Err(err) => ImplItemDefinitionOrError::Error(item.ident().clone(), err),
                    }
                }
                ImplItemDefinitionOrError::Error(..) => item.clone(),
            };
            // Published as it is built, so an item substituted later sees the ones before it
            // rather than an impl with no items at all.
            if let Some(partial) = &partial {
                let new_item = new_item.clone();
                partial.update(context.error_level, |impl_| {
                    Arc::make_mut(&mut impl_.0).items.push(new_item);
                    Ok(())
                })?;
            }
            inner.items.push(new_item);
        }

        inner.is_complete = self.0.is_complete;
        Ok(Self(Arc::new(inner)))
    }

    pub fn method(&self, ident: &Ident) -> Result<&MethodDefinition> {
        self.item(ident)?
            .as_method()
            .context(ErrorLevel::Detailed, "item is not a method")
    }

    pub fn method_mut(&mut self, name: &str) -> Result<&mut MethodDefinition> {
        let this = Arc::make_mut(&mut self.0);
        this.items
            .iter_mut()
            .find(|m| m.ident() == name)
            .with_context(ErrorLevel::Detailed, || {
                format!(
                    "no method {:?} in impl {} for {}",
                    name,
                    this.type_,
                    this.trait_.syn_item().ident
                )
            })?
            .to_result_mut()?
            .as_method_mut()
            .with_context(ErrorLevel::Detailed, || {
                format!(
                    "{:?} is not a method in impl {} for {}",
                    name,
                    this.type_,
                    this.trait_.syn_item().ident
                )
            })
    }

    pub fn syn_item(&self) -> &Arc<syn::ItemImpl> {
        &self.0.syn_item
    }

    /// The impl as declared, before any substitution.
    pub fn generic(&self, context: Definitions<'_>, error_level: ErrorLevel) -> Result<Self> {
        context
            .trait_impl_by_scope(&self.0.impl_scope_path)
            .context(error_level, "missing trait impl")?
            .resolved(context, error_level)
    }

    /// Whether `self` specializes `other`: every instance `self` applies to, `other` applies to
    /// as well. That is, `other`'s self type and trait instance can be instantiated to
    /// `self`'s, and `other`'s bounds then follow from `self`'s. Both must be generic forms.
    ///
    /// Bounds are decided strictly -- one that cannot be shown from `self`'s does not hold --
    /// and a bound on a parameter only holds if `self` states it. That includes the implicit
    /// `Sized`, which is how `impl<W: Write> SpecWriteFmt for &mut W` specializes
    /// `impl<W: Write + ?Sized> SpecWriteFmt for &mut W`.
    pub fn specializes(&self, other: &Self, context: Definitions<'_>) -> bool {
        let mut points: Vec<InferencePoint> = vec![
            InferenceTypePoint {
                expected: self.0.type_.clone(),
                provided: other.0.type_.clone(),
            }
            .into(),
        ];
        for (expected, provided) in self
            .0
            .trait_instance
            .params()
            .iter()
            .zip(other.0.trait_instance.params())
        {
            points.push(
                InferenceParamPoint {
                    expected: expected.clone(),
                    provided: provided.clone(),
                }
                .into(),
            );
        }
        let Ok(mapping) = infer_params(&points, ErrorLevel::Minimal) else {
            return false;
        };
        let substitution = SubstitutionContext::new(
            context.with_strict_bounds(),
            &mapping,
            &self.0.knowns,
            ErrorLevel::Minimal,
        );
        // `infer_params` maps parameters on either side, so the instantiation has to be
        // checked to really produce `self`'s header.
        if other.0.type_.substitute_params(substitution).ok().as_ref() != Some(&self.0.type_)
            || other
                .0
                .trait_instance
                .substitute_params(substitution)
                .ok()
                .as_ref()
                != Some(&self.0.trait_instance)
        {
            return false;
        }
        other
            .0
            .params
            .bounds()
            .items()
            .iter()
            .all(|bound| self.0.knowns.implies(bound, substitution))
    }

    /// Whether the impl leaves `ident` open to specialization: it is a `default impl`, or it
    /// declares that item `default`.
    pub fn is_default_item(&self, ident: &Ident) -> bool {
        let syn_item = self.syn_item();
        syn_item.modifiers.defaultness.is_some()
            || syn_item.items.iter().any(|item| match item {
                syn::ImplItem::Fn(item) => {
                    item.sig.ident == *ident && item.modifiers.defaultness.is_some()
                }
                syn::ImplItem::Const(item) => {
                    item.ident == *ident && item.modifiers.defaultness.is_some()
                }
                syn::ImplItem::Type(item) => {
                    item.ident == *ident && item.modifiers.defaultness.is_some()
                }
                _ => false,
            })
    }
}

/// The impl that runs `item` when all of `candidates` apply: the one that specializes every
/// other, each of which has to leave `item` open to specialization by declaring it, or the
/// whole impl, `default`. `Vec<u8>: SpecExtend<u8, Cloned<slice::Iter<'_, u8>>>` has the
/// `I: Iterator<Item = T>` impl and the `I: TrustedLen<Item = T>` one, which specializes it.
///
/// Anything else -- no impl specializes all the others, or one of those it does overrides an
/// item that is not `default` -- is a conflict.
pub fn most_specific_impl<'c>(
    context: Definitions<'_>,
    candidates: &'c [ResolvedTraitImpl],
    self_type: &Type,
    trait_instance: &TraitInstance,
    item: &Ident,
    error_level: ErrorLevel,
) -> Result<&'c ResolvedTraitImpl> {
    let generics = candidates
        .iter()
        .map(|candidate| candidate.generic(context, error_level))
        .collect::<Result<Vec<_>>>()?;
    let most_specific = (0..candidates.len()).find(|&index| {
        generics.iter().enumerate().all(|(other, generic)| {
            other == index
                || generics[index].specializes(generic, context)
                    && !generic.specializes(&generics[index], context)
        })
    });
    if let Some(index) = most_specific
        && candidates
            .iter()
            .enumerate()
            .all(|(other, candidate)| other == index || candidate.is_default_item(item))
    {
        return Ok(&candidates[index]);
    }
    let mut error = Error::new_without_snippet(
        ErrorId::ConflictingTraitImpl,
        &candidates[0].syn_item().impl_token,
        format!("conflicting implementations of trait `{trait_instance}` for type `{self_type}`"),
        error_level,
    );
    for (index, candidate) in candidates.iter().enumerate() {
        let message = if most_specific == Some(index) {
            format!(
                "this implementation is the most specific, but `{item}` is not `default` \
                 in every one it overrides"
            )
        } else {
            "matching implementation here".to_owned()
        };
        error = error.with_detail(&candidate.syn_item().impl_token, message);
    }
    bail!(error)
}
