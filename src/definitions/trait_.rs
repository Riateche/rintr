use {
    super::Bound,
    crate::{
        cache::Partial,
        definitions::impl_::scoped_fn,
        definitions::{
            ConstDefinition, DisplayValues, ImplItemDefinition, ImplOrTraitInfo, Knowns,
            MethodDefinition, ParamMapping, Parameter, ParameterValue, Parameters,
            SubstitutionContext, TraitImplItemKind, TypeParameter,
            bounds::{Bounds, Requirement, parse_requirements},
            trait_impl::{AssociatedTypeDefinition, AssociatedTypeParseInput},
        },
        error::{Context, Error, ErrorId, ErrorLevel, Result},
        infer::erase_regions_in_trait,
        namespace::NamespaceKind,
        packages::Definitions,
        scope::ScopeKind,
        scope_path::{ScopePath, ScopePathComponent},
        scoped,
        type_::{Type, UnresolvedAssociatedType},
    },
    derive_more::PartialEq,
    foldhash::HashSet,
    serde::{Deserialize, Serialize},
    std::{
        fmt::{self, Display},
        hash::{Hash, Hasher},
        sync::Arc,
    },
    syn::Ident,
};

// This is a naming disaster.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TraitItemItem {
    pub ident: Ident,
    pub kind: TraitItemItemKind,
    pub has_default: bool,
}

impl TraitItemItem {
    pub fn description_for_error(&self) -> String {
        let ident = &self.ident;
        match &self.kind {
            TraitItemItemKind::Method {
                has_receiver_argument,
                ..
            } => {
                if *has_receiver_argument {
                    format!("method `{ident}`")
                } else {
                    format!("associated function `{ident}`")
                }
            }
            TraitItemItemKind::Const { .. } => format!("const `{ident}`"),
            TraitItemItemKind::Type { .. } => format!("type `{ident}`"),
        }
    }
}

#[derive(derive_more::Debug, Clone, Serialize, Deserialize)]
pub enum TraitItemItemKind {
    Method {
        has_receiver_argument: bool,
        #[serde(with = "serde_rc")]
        #[debug(skip)]
        syn_item: Arc<syn::TraitItemFn>,
    },
    Const {
        #[serde(with = "serde_rc")]
        #[debug(skip)]
        syn_item: Arc<syn::TraitItemConst>,
    },
    Type {
        #[serde(with = "serde_rc")]
        #[debug(skip)]
        syn_item: Arc<syn::TraitItemType>,
    },
}

impl TraitItemItemKind {
    pub fn namespace(&self) -> NamespaceKind {
        match self {
            TraitItemItemKind::Method { .. } | TraitItemItemKind::Const { .. } => {
                NamespaceKind::Value
            }
            TraitItemItemKind::Type { .. } => NamespaceKind::Type,
        }
    }

    /// Returns `true` if the trait item item kind is [`Type`].
    ///
    /// [`Type`]: TraitItemItemKind::Type
    #[must_use]
    pub fn is_type(&self) -> bool {
        matches!(self, Self::Type { .. })
    }

    #[allow(dead_code)]
    pub fn is_method_with_receiver(&self) -> bool {
        matches!(
            self,
            Self::Method {
                has_receiver_argument: true,
                ..
            }
        )
    }
}

impl From<TraitItemItemKind> for TraitImplItemKind {
    fn from(value: TraitItemItemKind) -> Self {
        match value {
            TraitItemItemKind::Method {
                has_receiver_argument,
                ..
            } => TraitImplItemKind::Method {
                has_receiver_argument,
            },
            TraitItemItemKind::Const { .. } => TraitImplItemKind::Const,
            TraitItemItemKind::Type { .. } => TraitImplItemKind::Type,
        }
    }
}

#[derive(derive_more::Debug, Serialize, Deserialize)]
struct TraitItemInner {
    trait_path: TraitPath,
    #[serde(with = "serde_rc")]
    #[debug(skip)]
    syn_item: Arc<syn::ItemTrait>,
    items: Vec<TraitItemItem>,
    params: Vec<Parameter>,
    /// Scopes and bodies of the trait's own items, as built by scope initialization.
    #[serde(with = "serde_rc")]
    scoped_items: Arc<scoped::AssociatedItems>,
}

/// Type namespace item corresponding to a trait.
///
/// `TraitItem` is created and registered during scope initialization phase.
/// It can be used later at execution stage to obtain a `TraitDefinition`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TraitItem(#[serde(with = "serde_rc")] Arc<TraitItemInner>);

/// Trait item with its explicit type parameter values.
///
/// Implicit `Self` type parameter is omitted.
#[derive(Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TraitInstance {
    trait_: TraitItem,
    params: Vec<ParameterValue>,
}

impl fmt::Debug for TraitInstance {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TraitInstance")
            .field("trait_", &self.trait_.trait_path())
            .field("arguments", &self.params)
            .finish()
    }
}

impl Display for TraitInstance {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}{}",
            self.trait_.trait_path(),
            DisplayValues(&self.params)
        )
    }
}

impl TraitInstance {
    pub fn new(trait_: TraitItem, params: Vec<ParameterValue>) -> Self {
        Self { trait_, params }
    }

    pub fn trait_(&self) -> &TraitItem {
        &self.trait_
    }

    /// Generic arguments of the trait. Implicit `Self` type parameter is omitted.
    pub fn params(&self) -> &[ParameterValue] {
        &self.params
    }

    pub fn description_for_error(&self) -> String {
        format!("trait `{}`", self)
    }

    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        Ok(Self {
            trait_: self.trait_.clone(),
            params: self
                .params
                .iter()
                .map(|arg| arg.substitute_params(context))
                .collect::<Result<Vec<_>>>()?,
        })
    }

    pub fn definition(
        &self,
        context: Definitions<'_>,
        knowns: &Knowns,
        error_level: ErrorLevel,
    ) -> Result<TraitDefinition> {
        // What is kept is the same whatever lifetimes the arguments are written with, so it
        // is made without them.
        let this = &erase_regions_in_trait(self);
        // `this` is the whole mapping: the trait's explicit params paired with its arguments.
        let mapping = ParamMapping::from_param_pairs(
            this.trait_
                .explicit_params()
                .iter()
                .cloned()
                .zip(this.params.iter().cloned()),
        );
        let substitution_context = SubstitutionContext::new(context, &mapping, knowns, error_level);
        // Whether the bounds hold can only depend on who asks if an argument is in terms of
        // a type parameter. If none is, what is kept is the answer.
        if !this.has_type_params()
            && let Some(known) = context.global_caches.traits.get(this, error_level)
        {
            return known;
        }
        // Otherwise they are verified before the cache is consulted, so a failure caused by
        // the caller's knowns is never stored under a key that does not mention them.
        //
        // The bounds come from `scope_bounds` -- the same source `TraitDefinition::parse` uses --
        // rather than from the resolved definition, so that resolving the definition stays inside
        // the closure. Out here its `InProgress` partial would escape before `get_or_compute`
        // samples the partial epoch, and the incomplete definition would be memoized.
        context
            .scope_bounds(
                &this.trait_.trait_path().clone().into(),
                &Knowns::EMPTY,
                error_level,
            )?
            .substitute_params(substitution_context)?;
        context
            .global_caches
            .traits
            .get_or_compute(this, error_level, || {
                this.trait_
                    .definition(context, error_level)?
                    .substitute_params(substitution_context)
            })
    }

    pub fn has_unknowns(&self) -> bool {
        self.params.iter().any(|param| param.has_unknowns())
    }

    pub fn has_type_params(&self) -> bool {
        self.params.iter().any(|param| param.has_params())
    }

    /// Replace the trait's own `Self` in the arguments of `instance` with `self_type`.
    ///
    /// A trait written with arguments, as in `T: BitAnd<Output = T>`, gets the arguments it
    /// leaves out from their defaults in `parse_param_values`, before the self type
    /// is known. `Rhs = Self` then stands for `BitAnd`'s own `Self`, where `T` was meant. Only a
    /// default can name that parameter: a `Self` written in the path is the enclosing item's.
    pub fn with_self_type(
        &self,
        context: Definitions<'_>,
        self_type: &Type,
        knowns: &Knowns,
        error_level: ErrorLevel,
    ) -> Result<TraitInstance> {
        let mut mapping = ParamMapping::new();
        mapping.insert_type_mapping(
            Type::Parameter(self.trait_().self_param().clone()),
            self_type.clone(),
        );
        self.substitute_params(SubstitutionContext::new(
            context,
            &mapping,
            knowns,
            error_level,
        ))
    }
}

impl PartialEq for TraitItem {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}
impl Eq for TraitItem {}
impl Hash for TraitItem {
    fn hash<H: Hasher>(&self, state: &mut H) {
        Arc::as_ptr(&self.0).hash(state);
    }
}

impl TraitItem {
    pub fn new(
        trait_path: TraitPath,
        params: Vec<Parameter>,
        syn_item: syn::ItemTrait,
        scoped_items: scoped::AssociatedItems,
    ) -> Self {
        let items = syn_item
            .items
            .iter()
            .filter_map(|item| match item {
                syn::TraitItem::Const(item) => Some(TraitItemItem {
                    ident: item.ident.clone(),
                    kind: TraitItemItemKind::Const {
                        syn_item: Arc::new(item.clone()),
                    },
                    has_default: item.default.is_some(),
                }),
                syn::TraitItem::Fn(item) => Some(TraitItemItem {
                    ident: item.sig.ident.clone(),
                    kind: TraitItemItemKind::Method {
                        has_receiver_argument: matches!(
                            item.sig.inputs.first(),
                            Some(syn::FnArg::Receiver(_))
                        ),
                        syn_item: Arc::new(item.clone()),
                    },
                    has_default: item.default.is_some(),
                }),
                syn::TraitItem::Type(item) => Some(TraitItemItem {
                    ident: item.ident.clone(),
                    kind: TraitItemItemKind::Type {
                        syn_item: Arc::new(item.clone()),
                    },
                    has_default: item.default.is_some(),
                }),
                syn::TraitItem::Macro(_) | syn::TraitItem::Verbatim(_) | _ => None,
            })
            .collect();
        Self(Arc::new(TraitItemInner {
            trait_path,
            params,
            syn_item: Arc::new(syn_item),
            items,
            scoped_items: Arc::new(scoped_items),
        }))
    }

    /// Scopes and bodies of the trait's items, as built by scope initialization.
    pub fn scoped_items(&self) -> &scoped::AssociatedItems {
        &self.0.scoped_items
    }

    pub fn trait_path(&self) -> &TraitPath {
        &self.0.trait_path
    }

    /// Trait's generic parameters excluding implicit `Self` parameter.
    pub fn explicit_params(&self) -> &[Parameter] {
        self.0.params.get(1..).unwrap_or_else(|| {
            tracing::error!("empty params in trait");
            &self.0.params
        })
    }

    pub fn self_param(&self) -> &TypeParameter {
        self.0.params[0]
            .as_type()
            .expect("first trait param is always Self type")
    }

    /// Trait's generic arguments including implicit `Self` parameter.
    pub fn all_params(&self) -> &[Parameter] {
        &self.0.params
    }

    pub fn ident(&self) -> &Ident {
        &self.0.syn_item.ident
    }

    pub fn items(&self) -> &[TraitItemItem] {
        &self.0.items
    }

    pub fn item(&self, ident: &Ident) -> Result<&TraitItemItem> {
        self.0
            .items
            .iter()
            .find(|item| item.ident == *ident)
            .context(ErrorLevel::Detailed, "trait item not found by name")
    }

    pub fn syn_item(&self) -> &Arc<syn::ItemTrait> {
        &self.0.syn_item
    }

    /// Bounds declared by this trait's `impl`-level generics - most commonly supertraits.
    /// Parsed once: they are the bounds of the trait's scope.
    pub fn bounds(&self, context: Definitions<'_>, error_level: ErrorLevel) -> Result<Bounds> {
        let trait_scope_path = self.trait_path().clone().into();
        // No prior knowledge: trait bounds cannot refer to any outer items.
        context.scope_bounds(&trait_scope_path, &Knowns::EMPTY, error_level)
    }

    /// Parse what [`Self::bounds`] gives.
    pub fn parse_bounds(
        &self,
        context: Definitions<'_>,
        error_level: ErrorLevel,
    ) -> Result<Bounds> {
        let syn_item = &self.0.syn_item;
        let self_param = self.self_param();
        let trait_scope_path = self.trait_path().clone().into();
        // TODO: what's the proper order of parsing for normal bounds and self bounds?
        let bounds = Bounds::parse(
            context,
            &trait_scope_path,
            // No prior knowledge: trait bounds cannot refer to any outer items.
            &Knowns::EMPTY,
            &syn_item.generics,
            error_level,
        )?;
        let self_bounds = parse_requirements(
            context,
            &trait_scope_path,
            &bounds.clone().into_knowns(),
            &Type::Parameter(self_param.clone()),
            &syn_item.supertraits,
            error_level,
        )?;
        Ok(bounds.with_bounds(self_bounds))
    }

    /// Bounds declared on this trait's associated types, stated on the projections from
    /// `Self`: `type Int: Int;` gives `<Self as Trait>::Int: Int`.
    ///
    /// Kept apart from [`Self::bounds`], which elaborates a bound with the trait's own
    /// `bounds` only. Elaborating these in turn would not terminate for a trait reachable
    /// from its own associated type, such as `trait A: S {}` with `trait S { type X: A; }`.
    ///
    /// Parsed once.
    pub fn item_bounds(&self, context: Definitions<'_>, error_level: ErrorLevel) -> Result<Bounds> {
        let trait_scope_path: ScopePath = self.trait_path().clone().into();
        context
            .package_caches(trait_scope_path.package_id())?
            .trait_item_bounds
            .get_or_compute(
                &trait_scope_path,
                || {
                    Error::new(
                        ErrorId::CyclicDefinition,
                        self.ident(),
                        format!(
                            "cannot resolve bounds of the associated types of `{trait_scope_path}` \
                             because they depend on themselves"
                        ),
                        "cyclic definition",
                        error_level,
                    )
                },
                || self.parse_item_bounds(context, &trait_scope_path, error_level),
            )
    }

    fn parse_item_bounds(
        &self,
        context: Definitions<'_>,
        trait_scope_path: &ScopePath,
        error_level: ErrorLevel,
    ) -> Result<Bounds> {
        let self_type = Type::Parameter(self.self_param().clone());
        let trait_instance = TraitInstance::new(
            self.clone(),
            self.explicit_params()
                .iter()
                .map(|p| p.to_value())
                .collect(),
        );
        // A bound can name the trait's own items, e.g. `type IntoIter: Iterator<Item =
        // Self::Item>`.
        let mut knowns = self.bounds(context, error_level)?.into_knowns();
        knowns.add_assumed(Bound::Type {
            type_: self_type.clone(),
            requirements: vec![Requirement::Trait(trait_instance.clone())],
            span: self.ident().span().clone(),
        });
        let mut output = Vec::new();
        for item in &self.0.syn_item.items {
            let syn::TraitItem::Type(item) = item else {
                continue;
            };
            // Bounds on generic associated types cannot be expressed here yet.
            if item.bounds.is_empty()
                || item.generics.type_params().next().is_some()
                || item.generics.const_params().next().is_some()
            {
                continue;
            }
            let projection = UnresolvedAssociatedType::new(
                self_type.clone(),
                trait_instance.clone(),
                item.ident.clone(),
            )
            .into();
            output.extend(parse_requirements(
                context,
                trait_scope_path,
                &knowns,
                &projection,
                &item.bounds,
                error_level,
            )?);
        }
        Ok(Bounds::empty().with_bounds(output))
    }

    pub fn definition(
        &self,
        context: Definitions<'_>,
        error_level: ErrorLevel,
    ) -> Result<TraitDefinition> {
        let path: ScopePath = self.0.trait_path.clone().into();
        context
            .package_caches(path.package_id())?
            .traits
            .get_or_compute_partial(
                &path,
                || {
                    Error::new(
                        ErrorId::CyclicDefinition,
                        &self.0.syn_item.ident,
                        format!("cannot resolve trait `{path}` because it depends on itself"),
                        "cyclic definition",
                        error_level,
                    )
                },
                |partial| {
                    TraitDefinition::parse(
                        partial,
                        context,
                        self,
                        self.0.syn_item.clone(),
                        error_level,
                    )
                },
            )
    }

    pub fn is_in_scope(&self, ctx: Definitions<'_>, scope_path: &ScopePath) -> Result<bool> {
        let mut visited_scopes = HashSet::default();
        visited_scopes.insert(scope_path.clone());
        if self.is_available_from_scope(ctx, scope_path, scope_path, &mut visited_scopes)? {
            return Ok(true);
        }
        // TODO: depends on edition and dependencies
        let core_prelude_path = ScopePath::parse_std_module_path("core::prelude::rust_2024")?;
        self.is_available_from_scope(ctx, &core_prelude_path, scope_path, &mut visited_scopes)
    }

    fn is_available_from_scope(
        &self,
        ctx: Definitions<'_>,
        base_scope_path: &ScopePath,
        from_scope_path: &ScopePath,
        visited_scopes: &mut HashSet<ScopePath>,
    ) -> Result<bool> {
        let scope = ctx.item_graph.scope(base_scope_path)?;
        if scope.type_namespace.all().any(|item| {
            item.kind.as_trait() == Some(self) && item.visibility.is_visible_in(from_scope_path)
        }) {
            return Ok(true);
        }

        for import in &scope.glob_imports {
            if visited_scopes.insert(import.base_scope.clone()) {
                if self.is_available_from_scope(
                    ctx,
                    &import.base_scope,
                    from_scope_path,
                    visited_scopes,
                )? {
                    return Ok(true);
                }
            }
        }

        if !matches!(scope.kind, ScopeKind::Module | ScopeKind::PackageRoot)
            && let Some(parent_path) = base_scope_path.parent()
        {
            if visited_scopes.insert(parent_path.clone()) {
                if self.is_available_from_scope(
                    ctx,
                    &parent_path,
                    from_scope_path,
                    visited_scopes,
                )? {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }
}

/// Path to a trait - like `ScopePath`, but guaranteed to end with a trait ident.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TraitPath {
    pub parent_scope_path: ScopePath,
    pub ident: Ident,
}

impl Display for TraitPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}::{}", self.parent_scope_path, self.ident)
    }
}

impl From<TraitPath> for ScopePath {
    fn from(value: TraitPath) -> Self {
        value
            .parent_scope_path
            .join(ScopePathComponent::Trait(value.ident.clone()))
    }
}

#[derive(derive_more::Debug, Clone, Serialize, Deserialize)]
struct TraitDefinitionInner {
    instance: TraitInstance,
    // Trait's own bounds (e.g. supertraits).
    bounds: Bounds,
    // Trait items can assume that `Self` implements the trait.
    knowns: Knowns,
    items: Vec<ImplItemDefinition>,
    #[serde(with = "serde_rc")]
    #[debug(skip)]
    syn_item: Arc<syn::ItemTrait>,
    is_complete: bool,
}

/// `trait` item with resolved types.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TraitDefinition(#[serde(with = "serde_rc")] Arc<TraitDefinitionInner>);

impl PartialEq for TraitDefinition {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}
impl Eq for TraitDefinition {}
impl Hash for TraitDefinition {
    fn hash<H: Hasher>(&self, state: &mut H) {
        Arc::as_ptr(&self.0).hash(state);
    }
}

impl TraitDefinition {
    fn parse(
        partial: Partial<'_, ScopePath, TraitDefinition>,
        context: Definitions<'_>,
        trait_item: &TraitItem,
        syn_item: Arc<syn::ItemTrait>,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        let trait_scope_path: ScopePath = trait_item.trait_path().clone().into();
        let scoped_items = trait_item.scoped_items();
        let trait_instance = TraitInstance::new(
            trait_item.clone(),
            trait_item
                .explicit_params()
                .iter()
                .map(|p| p.to_value())
                .collect(),
        );

        let params = trait_item.all_params();
        // Traits don't inherit knowns from outer items.
        let bounds = context.scope_bounds(&trait_scope_path, &Knowns::EMPTY, error_level)?;
        let params =
            Parameters::parse_with_defaults(context, &trait_scope_path, params, error_level)?;
        let self_type = Type::Parameter(trait_item.self_param().clone());
        let mut knowns = params.bounds().clone().into_knowns();
        // The trait's items can assume that `self_type` implements the trait.
        knowns.add_assumed(Bound::Type {
            type_: self_type.clone(),
            requirements: vec![Requirement::Trait(trait_instance.clone())],
            span: syn_item.ident.span().clone(),
        });

        // Resolving the trait's own items can lead back to the trait, so publish a
        // skeleton first and fill it in as items are parsed.
        partial.publish(Self(Arc::new(TraitDefinitionInner {
            instance: trait_instance.clone(),
            bounds: bounds.clone(),
            knowns: knowns.clone(),
            syn_item: syn_item.clone(),
            items: Vec::new(),
            is_complete: false,
        })));

        // First pass: types only.
        for item in &syn_item.items {
            if let syn::TraitItem::Type(item) = item {
                let type_scope_path =
                    trait_scope_path.join(ScopePathComponent::Type(item.ident.clone()));
                let item = ImplItemDefinition::Type(AssociatedTypeDefinition::parse(
                    AssociatedTypeParseInput {
                        context,
                        self_type: &self_type,
                        trait_: &trait_instance,
                        impl_or_trait_params: &params,
                        type_scope_path: &type_scope_path,
                        ident: &item.ident,
                        syn_type: item.default.as_ref().map(|(_eq, t)| t),
                        error_level,
                        impl_or_trait_knowns: &knowns,
                    },
                )?);
                partial.update(error_level, |definition| {
                    Arc::make_mut(&mut definition.0).items.push(item);
                    Ok(())
                })?;
            }
        }
        // `Self: Trait` and the supertraits bring the bounds on their associated types, which
        // is how `Self::Int::ZERO` finds `ZERO` with `type Int: Int;`. Added once the types
        // are in place, since such a bound can name one of them.
        knowns = knowns
            .as_bounds()
            .clone()
            .with_item_bounds(context, &knowns, error_level)
            .into_knowns();
        partial.update(error_level, |definition| {
            Arc::make_mut(&mut definition.0).knowns = knowns.clone();
            Ok(())
        })?;
        // Second pass: methods and consts.
        let trait_info = ImplOrTraitInfo {
            self_type: &self_type,
            trait_instance: Some(&trait_instance),
            params: &params,
            knowns: &knowns,
        };
        for item in &syn_item.items {
            let item = match item {
                syn::TraitItem::Const(item) => {
                    let const_ = ConstDefinition::parse_in_trait(
                        context,
                        &trait_scope_path,
                        &trait_info,
                        item,
                        scoped_items.const_(&item.ident).cloned(),
                        error_level,
                    )?;
                    ImplItemDefinition::Const(const_)
                }
                syn::TraitItem::Fn(item) => {
                    let method = MethodDefinition::parse(
                        context,
                        &trait_info,
                        Arc::new(item.clone()),
                        scoped_fn(scoped_items, &item.sig.ident, error_level)?,
                        error_level,
                    )?;
                    ImplItemDefinition::Method(method)
                }
                syn::TraitItem::Type(_)
                | syn::TraitItem::Macro(_)
                | syn::TraitItem::Verbatim(_)
                | _ => continue,
            };

            partial.update(error_level, |definition| {
                Arc::make_mut(&mut definition.0).items.push(item);
                Ok(())
            })?;
        }
        let mut complete = None;
        partial.update(error_level, |definition| {
            Arc::make_mut(&mut definition.0).is_complete = true;
            complete = Some(definition.clone());
            Ok(())
        })?;
        complete.context(error_level, "missing trait definition")
    }

    pub fn syn_item(&self) -> &Arc<syn::ItemTrait> {
        &self.0.syn_item
    }

    pub fn items(&self) -> &[ImplItemDefinition] {
        &self.0.items
    }

    pub fn item(&self, ident: &Ident) -> Result<&ImplItemDefinition> {
        self.0
            .items
            .iter()
            .find(|i| i.ident() == ident)
            .context(ErrorLevel::Detailed, "trait item not found by name")
    }

    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        if context.mapping.is_empty() {
            return Ok(self.clone());
        }
        let bounds = self.0.bounds.substitute_params(context)?;
        let knowns = self.0.knowns.substitute_params(context)?;
        let context = context.with_knowns(&knowns);
        Ok(TraitDefinition(Arc::new(TraitDefinitionInner {
            instance: self.0.instance.substitute_params(context)?,
            items: self
                .0
                .items
                .iter()
                .map(|item| item.substitute_params(context))
                .collect::<Result<_>>()?,
            syn_item: self.0.syn_item.clone(),
            is_complete: self.0.is_complete,
            bounds,
            knowns,
        })))
    }

    pub fn instance(&self) -> &TraitInstance {
        &self.0.instance
    }
}
