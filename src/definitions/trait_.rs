use {
    crate::{
        context::InterpreterContext,
        definitions::{
            ConstDefinition, ImplItemDefinition, MethodDefinition, TraitImplItemKind,
            TypeParameter, TypeParameters, bounds::Bounds, trait_impl::AssociatedTypeDefinition,
        },
        error::{Context, ErrorLevel, Result},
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
    parking_lot::Mutex,
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
    std::{
        fmt::Display,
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
    #[serde(with = "serde_rc")]
    definition: Arc<Mutex<Option<TraitDefinition>>>,
}

/// Type namespace item corresponding to a trait.
///
/// `TraitItem` is created and registered during scope initialization phase.
/// It can be used later at execution stage to obtain a `TraitDefinition`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TraitItem(#[serde(with = "serde_rc")] Arc<TraitItemInner>);

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TraitInstance {
    pub trait_: TraitItem,
    pub arguments: Vec<Type>,
}

impl Display for TraitInstance {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.trait_.trait_path())?;
        if !self.arguments.is_empty() {
            write!(f, "<{}>", self.arguments.iter().format(", "))?;
        }
        Ok(())
    }
}

impl TraitInstance {
    #[expect(dead_code)]
    pub fn new(trait_: TraitItem, arguments: Vec<Type>) -> Self {
        Self { trait_, arguments }
    }

    pub fn description_for_error(&self) -> String {
        format!("trait `{}`", self)
    }

    pub fn substitute_params(
        &self,
        context: &InterpreterContext,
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

    pub fn arguments(&self) -> &[Type] {
        &self.arguments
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
            definition: Arc::new(Mutex::new(None)),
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

    pub fn definition(
        &self,
        context: &InterpreterContext,
        error_level: ErrorLevel,
    ) -> Result<TraitDefinition> {
        let mut lock = self.0.definition.lock();
        if let Some(value) = &*lock {
            return Ok(value.clone());
        }
        let definition = TraitDefinition::parse(
            context,
            self,
            Arc::new(self.0.syn_item.clone()),
            error_level,
        )?;
        *lock = Some(definition.clone());
        Ok(definition)
    }

    pub fn is_in_scope(&self, ctx: &InterpreterContext, scope_path: &ScopePath) -> Result<bool> {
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
        ctx: &InterpreterContext,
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
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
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

#[derive(Derivative, Serialize, Deserialize)]
#[derivative(Debug)]
struct TraitDefinitionInner {
    default_items: Vec<ImplItemDefinition>,
    #[serde(with = "serde_rc")]
    #[derivative(Debug = "ignore")]
    syn_item: Arc<syn::ItemTrait>,
    trait_item: TraitItem,
    type_params: TypeParameters,
}

/// `trait` item with resolved types (not yet though).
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
    pub fn parse(
        context: &InterpreterContext,
        trait_item: &TraitItem,
        syn_item: Arc<syn::ItemTrait>,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        let mut default_items = Vec::new();
        let trait_scope_path = trait_item.trait_path().clone().into();
        let params = trait_item.all_generics();
        let bounds = Bounds::parse(context, &trait_scope_path, &syn_item.generics, error_level)?;
        let type_params = TypeParameters::new(params.to_vec(), bounds.clone());
        let self_type = Type::GenericParameter(
            trait_item
                .all_generics()
                .first()
                .context(error_level, "missing Self param")?
                .clone(),
        );
        for item in &syn_item.items {
            match item {
                syn::TraitItem::Const(item) => {
                    if item.default.is_some() {
                        let const_ = ConstDefinition::parse_trait(
                            context,
                            &trait_scope_path,
                            &self_type,
                            type_params.clone(),
                            item,
                            error_level,
                        )?;
                        default_items.push(ImplItemDefinition::Const(const_));
                    }
                }
                syn::TraitItem::Fn(item) => {
                    if item.default.is_some() {
                        let method = MethodDefinition::parse(
                            context,
                            &trait_scope_path,
                            type_params.clone(),
                            &self_type,
                            Arc::new(item.clone()),
                            error_level,
                        )?;
                        default_items.push(ImplItemDefinition::Method(method));
                    }
                }
                syn::TraitItem::Type(item) => {
                    if let Some((_eq, default)) = &item.default {
                        let type_scope_path =
                            trait_scope_path.join(ScopePathComponent::Type(item.ident.clone()));
                        default_items.push(ImplItemDefinition::Type(
                            AssociatedTypeDefinition::parse(
                                context,
                                &self_type,
                                &type_scope_path,
                                &item.ident,
                                &item.generics,
                                default,
                                error_level,
                            )?,
                        ));
                    }
                }
                syn::TraitItem::Macro(_) | syn::TraitItem::Verbatim(_) | _ => {}
            }
        }
        Ok(Self(Arc::new(TraitDefinitionInner {
            syn_item,
            default_items,
            trait_item: trait_item.clone(),
            type_params,
        })))
    }

    pub fn syn_item(&self) -> &Arc<syn::ItemTrait> {
        &self.0.syn_item
    }

    pub fn default_items(&self) -> &[ImplItemDefinition] {
        &self.0.default_items
    }
}
