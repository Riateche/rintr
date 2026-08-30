use {
    super::Bound,
    crate::{
        bail,
        context::Definitions,
        definitions::{
            ConstDefinition, ImplItemDefinition, MethodDefinition, Partial, TraitImplItemKind,
            TypeParameter, TypeParameters,
            bounds::{Bounds, Requirement, parse_requirements},
            trait_impl::{AssociatedTypeDefinition, AssociatedTypeParseInput},
        },
        error::{Context, Error, ErrorId, ErrorLevel, Result},
        namespace::NamespaceKind,
        scope::ScopeKind,
        scope_path::{ScopePath, ScopePathComponent},
        type_::Type,
    },
    derivative::Derivative,
    derive_more::PartialEq,
    foldhash::HashSet,
    indexmap::IndexMap,
    itertools::Itertools,
    proc_macro2::Span,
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

#[derive(Derivative, Clone, Serialize, Deserialize)]
#[derivative(Debug)]
pub enum TraitItemItemKind {
    Method {
        has_receiver_argument: bool,
        #[serde(with = "serde_rc")]
        #[derivative(Debug = "ignore")]
        syn_item: Arc<syn::TraitItemFn>,
    },
    Const {
        #[serde(with = "serde_rc")]
        #[derivative(Debug = "ignore")]
        syn_item: Arc<syn::TraitItemConst>,
    },
    Type {
        #[serde(with = "serde_rc")]
        #[derivative(Debug = "ignore")]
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

#[derive(Derivative, Serialize, Deserialize)]
#[derivative(Debug)]
struct TraitItemInner {
    trait_path: TraitPath,
    #[derivative(Debug = "ignore")]
    syn_item: syn::ItemTrait,
    items: Vec<TraitItemItem>,
    generics: Vec<TypeParameter>,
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
    arguments: Vec<Type>,
}

impl fmt::Debug for TraitInstance {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TraitInstance")
            .field("trait_", &self.trait_.trait_path())
            .field("arguments", &self.arguments)
            .finish()
    }
}

impl Display for TraitInstance {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.trait_.trait_path())?;
        if !self.arguments.is_empty() {
            write!(f, "<{}>", self.arguments.iter().format(", "))?;
        }
        Ok(())
    }
}

impl TraitInstance {
    pub fn new(trait_: TraitItem, arguments: Vec<Type>) -> Self {
        Self { trait_, arguments }
    }

    pub fn trait_(&self) -> &TraitItem {
        &self.trait_
    }

    pub fn arguments(&self) -> &[Type] {
        &self.arguments
    }

    pub fn description_for_error(&self) -> String {
        format!("trait `{}`", self)
    }

    pub fn substitute_params(
        &self,
        context: Definitions<'_>,
        span: &Span,
        mapping: &IndexMap<Type, Type>,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        Ok(Self {
            trait_: self.trait_.clone(),
            arguments: self
                .arguments
                .iter()
                .map(|arg| arg.substitute_params(context, span, mapping, error_level))
                .collect::<Result<Vec<_>>>()?,
        })
    }

    pub fn definition(
        &self,
        context: Definitions<'_>,
        span: &Span,
        error_level: ErrorLevel,
    ) -> Result<TraitDefinition> {
        let mapping = self
            .trait_
            .explicit_generics()
            .iter()
            .cloned()
            .map(Type::GenericParameter)
            .zip(self.arguments.iter().cloned())
            .collect();
        self.trait_
            .definition(context, error_level)?
            .substitute_params(context, span, &mapping, error_level)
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
        generics: Vec<TypeParameter>,
        syn_item: syn::ItemTrait,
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
            generics,
            syn_item,
            items,
        }))
    }

    pub fn trait_path(&self) -> &TraitPath {
        &self.0.trait_path
    }

    /// Trait's generic arguments excluding implicit `Self` parameter.
    pub fn explicit_generics(&self) -> &[TypeParameter] {
        self.0.generics.get(1..).unwrap_or_else(|| {
            tracing::error!("empty generics in trait");
            &self.0.generics
        })
    }

    #[expect(dead_code)]
    pub fn self_param(&self) -> &TypeParameter {
        &self.0.generics[0]
    }

    /// Trait's generic arguments including implicit `Self` parameter.
    pub fn all_generics(&self) -> &[TypeParameter] {
        &self.0.generics
    }

    pub fn ident(&self) -> &Ident {
        &self.0.syn_item.ident
    }

    pub fn items(&self) -> &[TraitItemItem] {
        &self.0.items
    }

    pub fn syn_item(&self) -> &syn::ItemTrait {
        &self.0.syn_item
    }

    /// Bounds declared by this trait's `impl`-level generics, plus the implicit
    /// `Self: ThisTrait + <supertraits>` bound that every trait carries.
    pub fn declared_bounds(
        &self,
        context: Definitions<'_>,
        trait_scope_path: &ScopePath,
        error_level: ErrorLevel,
    ) -> Result<Bounds> {
        let syn_item = &self.0.syn_item;
        let params = self.all_generics();
        let self_param = params
            .first()
            .context(error_level, "trait is missing its `Self` parameter")?;
        let mut bounds = Bounds::parse(context, trait_scope_path, &syn_item.generics, error_level)?;
        let mut self_requirements = parse_requirements(
            context,
            trait_scope_path,
            &Type::GenericParameter(self_param.clone()),
            &syn_item.supertraits,
            error_level,
        )?;
        self_requirements.push(Requirement::Trait(TraitInstance::new(
            self.clone(),
            self.explicit_generics()
                .iter()
                .cloned()
                .map(Type::GenericParameter)
                .collect(),
        )));
        bounds.add(Bound::Type {
            type_: Type::GenericParameter(self_param.clone()),
            requirements: self_requirements,
            span: syn_item.ident.span().clone(),
        });
        Ok(bounds)
    }

    pub fn definition(
        &self,
        context: Definitions<'_>,
        error_level: ErrorLevel,
    ) -> Result<TraitDefinition> {
        let path: ScopePath = self.0.trait_path.clone().into();
        context
            .scopes
            .package(path.package_id())?
            .definitions()
            .traits
            .get_or_parse_partial(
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
                        Arc::new(self.0.syn_item.clone()),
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
        let scope = ctx.scopes.get(base_scope_path)?;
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

/// The trait instance a trait item belongs to, together with its `Self` type, taken
/// from the trait's generic parameters as they currently stand.
///
/// Returns `None` while `Self` is still generic: until it is known, there is no single
/// implementation the item could refer to.
pub fn instantiated_trait(
    context: Definitions<'_>,
    trait_generics: &TypeParameters,
) -> Result<Option<(Type, TraitInstance)>> {
    // `Self` is the first of a trait's generic parameters, and it is declared by the
    // trait, so its declaration scope is the trait's own scope.
    let Some((self_type, arguments)) = trait_generics.values().split_first() else {
        return Ok(None);
    };
    if self_type.has_type_params() {
        return Ok(None);
    }
    let (parent_scope_path, trait_component) = trait_generics
        .params()
        .first()
        .context(ErrorLevel::Detailed, "trait without a `Self` parameter")?
        .declaration_scope_path()
        .split_last()
        .context(ErrorLevel::Detailed, "trait scope without a parent")?;
    let ScopePathComponent::Trait(ident) = trait_component else {
        bail!(ErrorLevel::Detailed, "unexpected kind of trait scope");
    };
    let trait_instance = TraitInstance {
        trait_: context
            .scopes
            .trait_item(&TraitPath {
                parent_scope_path,
                ident,
            })?
            .clone(),
        arguments: arguments.to_vec(),
    };
    Ok(Some((self_type.clone(), trait_instance)))
}

impl From<TraitPath> for ScopePath {
    fn from(value: TraitPath) -> Self {
        value
            .parent_scope_path
            .join(ScopePathComponent::Trait(value.ident.clone()))
    }
}

#[derive(Derivative, Clone, Serialize, Deserialize)]
#[derivative(Debug)]
struct TraitDefinitionInner {
    trait_instance: TraitInstance,
    items: Vec<ImplItemDefinition>,
    #[serde(with = "serde_rc")]
    #[derivative(Debug = "ignore")]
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
        let trait_scope_path = trait_item.trait_path().clone().into();
        let trait_instance = TraitInstance::new(
            trait_item.clone(),
            trait_item
                .explicit_generics()
                .iter()
                .cloned()
                .map(Type::GenericParameter)
                .collect(),
        );

        // Resolving the trait's own items can lead back to the trait, so publish a
        // skeleton first and fill it in as items are parsed.
        partial.publish(Self(Arc::new(TraitDefinitionInner {
            trait_instance: trait_instance.clone(),
            syn_item: syn_item.clone(),
            items: Vec::new(),
            is_complete: false,
        })));

        let params = trait_item.all_generics();
        let bounds = context
            .scopes
            .scope_bounds(context, &trait_scope_path, error_level)?;
        let type_params = TypeParameters::new(params.to_vec(), bounds.clone());
        let self_type = Type::GenericParameter(
            trait_item
                .all_generics()
                .first()
                .context(error_level, "missing Self param")?
                .clone(),
        );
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
                        type_scope_path: &type_scope_path,
                        ident: &item.ident,
                        syn_type: item.default.as_ref().map(|(_eq, t)| t),
                        error_level,
                    },
                )?);
                partial.update(error_level, |definition| {
                    Arc::make_mut(&mut definition.0).items.push(item);
                    Ok(())
                })?;
            }
        }
        // Second pass: methods and consts.
        for item in &syn_item.items {
            let item = match item {
                syn::TraitItem::Const(item) => {
                    let const_ = ConstDefinition::parse_trait(
                        context,
                        &trait_scope_path,
                        &self_type,
                        type_params.clone(),
                        item,
                        error_level,
                    )?;
                    ImplItemDefinition::Const(const_)
                }
                syn::TraitItem::Fn(item) => {
                    let method = MethodDefinition::parse(
                        context,
                        &trait_scope_path,
                        type_params.clone(),
                        &self_type,
                        Arc::new(item.clone()),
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

    pub fn substitute_params(
        &self,
        context: Definitions<'_>,
        span: &Span,
        mapping: &IndexMap<Type, Type>,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        Ok(TraitDefinition(Arc::new(TraitDefinitionInner {
            trait_instance: self.0.trait_instance.substitute_params(
                context,
                span,
                mapping,
                error_level,
            )?,
            items: self
                .0
                .items
                .iter()
                .map(|item| item.substitute_params(context, span, mapping, None, error_level))
                .collect::<Result<_>>()?,
            syn_item: self.0.syn_item.clone(),
            is_complete: self.0.is_complete,
        })))
    }
}
