use {
    crate::{
        context::InterpreterContext,
        definitions::{
            ConstDefinition, GenericParams, GenericTypeParameter, ImplItemDefinition,
            MethodDefinition, bounds::Bounds,
        },
        executor::syn_type_to_type,
        name_resolver::{PathContext, resolve_path_as_trait},
        scope::ScopeKind,
        scope_path::{ScopePath, ScopePathComponent},
        type_::Type,
    },
    anyhow::{Context, bail, ensure},
    derive_more::PartialEq,
    foldhash::HashSet,
    indexmap::IndexMap,
    itertools::Itertools,
    parking_lot::{MappedMutexGuard, Mutex, MutexGuard},
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
    std::{
        fmt::Display,
        hash::{Hash, Hasher},
        iter::once,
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

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum TraitItemItemKind {
    Method {
        has_receiver_argument: bool,
        #[serde(with = "serde_rc")]
        syn_item: Arc<syn::TraitItemFn>,
    },
    Const {
        #[serde(with = "serde_rc")]
        syn_item: Arc<syn::TraitItemConst>,
    }, //...
}

#[derive(Debug, Serialize, Deserialize)]
struct TraitItemInner {
    trait_path: TraitPath,
    syn_item: syn::ItemTrait,
    items: Vec<TraitItemItem>,
    generics: Vec<GenericTypeParameter>,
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

    pub fn substitute_params(&self, mapping: &IndexMap<GenericTypeParameter, Type>) -> Self {
        Self {
            trait_: self.trait_.clone(),
            arguments: self
                .arguments
                .iter()
                .map(|arg| arg.substitute_params(mapping))
                .collect(),
        }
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
        generics: Vec<GenericTypeParameter>,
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
                syn::TraitItem::Type(_)
                | syn::TraitItem::Macro(_)
                | syn::TraitItem::Verbatim(_)
                | _ => None,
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
    pub fn explicit_generics(&self) -> &[GenericTypeParameter] {
        self.0.generics.get(1..).unwrap_or_else(|| {
            tracing::error!("empty generics in trait");
            &self.0.generics
        })
    }

    /// Trait's generic arguments including implicit `Self` parameter.
    pub fn all_generics(&self) -> &[GenericTypeParameter] {
        &self.0.generics
    }

    pub fn ident(&self) -> &Ident {
        &self.0.syn_item.ident
    }

    pub fn syn_item(&self) -> &syn::ItemTrait {
        &self.0.syn_item
    }

    pub fn items(&self) -> &[TraitItemItem] {
        &self.0.items
    }

    pub fn definition(&self, context: &InterpreterContext) -> anyhow::Result<TraitDefinition> {
        let mut lock = self.0.definition.lock();
        if let Some(value) = &*lock {
            return Ok(value.clone());
        }
        let definition = TraitDefinition::parse(context, self, Arc::new(self.0.syn_item.clone()))?;
        *lock = Some(definition.clone());
        Ok(definition)
    }

    pub fn is_in_scope(
        &self,
        ctx: &InterpreterContext,
        scope_path: &ScopePath,
    ) -> anyhow::Result<bool> {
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
    ) -> anyhow::Result<bool> {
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

// TODO: remove?
#[derive(Debug, Serialize, Deserialize)]
struct TraitDefinitionInner {
    default_items: Vec<TraitImplItemDefinition>,
    #[serde(with = "serde_rc")]
    syn_item: Arc<syn::ItemTrait>,
    trait_item: TraitItem,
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
    ) -> anyhow::Result<Self> {
        let mut default_items = Vec::new();
        let trait_scope_path = trait_item.trait_path().clone().into();
        let params = trait_item.all_generics();
        let bounds = Bounds::parse(context, &trait_scope_path, &syn_item.generics)?;
        let params = GenericParams::new(params.to_vec(), bounds.clone());
        let self_type = Type::GenericParameter(
            trait_item
                .all_generics()
                .first()
                .context("missing Self param")?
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
                            params.clone(),
                            item,
                        )?;
                        default_items.push(TraitImplItemDefinition::Const(const_));
                    }
                }
                syn::TraitItem::Fn(item) => {
                    if item.default.is_some() {
                        let method = MethodDefinition::parse(
                            context,
                            &trait_scope_path,
                            bounds.clone(),
                            &self_type,
                            Arc::new(item.clone()),
                        )?;
                        default_items.push(TraitImplItemDefinition::Method(method));
                    }
                }
                syn::TraitItem::Type(_)
                | syn::TraitItem::Macro(_)
                | syn::TraitItem::Verbatim(_)
                | _ => {}
            }
        }
        Ok(Self(Arc::new(TraitDefinitionInner {
            syn_item,
            default_items,
            trait_item: trait_item.clone(),
        })))
    }

    pub fn syn_item(&self) -> &Arc<syn::ItemTrait> {
        &self.0.syn_item
    }

    pub fn default_items(&self) -> &[TraitImplItemDefinition] {
        &self.0.default_items
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TraitImplItemInfo {
    pub ident: Ident,
    pub kind: TraitImplItemKind,
    pub use_default: bool,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub enum TraitImplItemKind {
    Method { has_receiver_argument: bool },
    Const,
    //...
}

impl TraitImplItemKind {
    /// Returns `true` if the trait impl item kind is [`Method`].
    ///
    /// [`Method`]: TraitImplItemKind::Method
    #[must_use]
    #[expect(dead_code)]
    pub fn is_method(&self) -> bool {
        matches!(self, Self::Method { .. })
    }
}

#[derive(Debug, Clone)]
pub struct TraitImplItem {
    pub trait_impl: TraitImpl,
    pub ident: Ident,
    #[expect(dead_code)]
    pub use_default: bool,
    pub kind: TraitImplItemKind,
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

    #[expect(dead_code)]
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
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct TraitImplInner {
    impl_scope_path: Option<ScopePath>,
    generics: Vec<GenericTypeParameter>,
    self_type: Type,
    trait_instance: TraitInstance,
    items: Vec<TraitImplItemInfo>,
    #[serde(with = "serde_rc")]
    syn_item: Option<Arc<syn::ItemImpl>>,
    #[serde(with = "serde_rc")]
    resolved: Arc<Mutex<Option<ResolvedTraitImpl>>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum TraitImplItemDefinition {
    Method(MethodDefinition),
    Const(ConstDefinition),
}

impl From<TraitImplItemDefinition> for ImplItemDefinition {
    fn from(value: TraitImplItemDefinition) -> Self {
        match value {
            TraitImplItemDefinition::Method(item) => Self::Method(item),
            TraitImplItemDefinition::Const(item) => Self::Const(item),
        }
    }
}

impl TraitImplItemDefinition {
    pub fn as_method(&self) -> Option<&MethodDefinition> {
        if let Self::Method(v) = self {
            Some(v)
        } else {
            None
        }
    }

    pub fn as_method_mut(&mut self) -> Option<&mut MethodDefinition> {
        if let Self::Method(v) = self {
            Some(v)
        } else {
            None
        }
    }

    pub fn ident(&self) -> &Ident {
        match self {
            TraitImplItemDefinition::Method(item) => item.ident(),
            TraitImplItemDefinition::Const(item) => item.ident(),
        }
    }

    pub fn description_for_error(&self) -> String {
        match self {
            TraitImplItemDefinition::Method(item) => format!("method `{}`", item.ident()),
            TraitImplItemDefinition::Const(item) => format!("const `{}`", item.ident()),
        }
    }

    pub fn instantiate_impl(
        &self,
        mapping: &IndexMap<GenericTypeParameter, Type>,
        context: &InterpreterContext,
        span: &Span,
    ) -> anyhow::Result<Self> {
        match self {
            Self::Method(definition) => Ok(Self::Method(
                definition.instantiate_impl(mapping, context, span)?,
            )),
            Self::Const(definition) => Ok(Self::Const(
                definition.instantiate_impl(mapping, context, span)?,
            )),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ResolvedTraitImplInner {
    type_: Type,
    trait_instance: TraitInstance,
    trait_: TraitDefinition,
    generics: GenericParams,
    items: Vec<TraitImplItemDefinition>,
    #[serde(with = "serde_rc")]
    syn_item: Arc<syn::ItemImpl>,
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
    pub fn parse(
        context: &InterpreterContext,
        impl_scope_path: &ScopePath,
        trait_instance: &TraitInstance,
        self_type: &Type,
        syn_item: Arc<syn::ItemImpl>,
    ) -> anyhow::Result<Self> {
        let generics = context.scopes.get(impl_scope_path)?.generics.clone();
        let bounds = Bounds::parse(context, impl_scope_path, &syn_item.generics)?;
        let generics = GenericParams::new(generics, bounds);
        let trait_parent_scope_path = trait_instance.trait_.trait_path().parent_scope_path.clone();
        let resolved_trait = context
            .scopes
            .get(&trait_parent_scope_path)?
            .type_namespace
            .get(trait_instance.trait_.ident())
            .context("missing trait item")?
            .kind
            .as_trait()
            .context("expected trait item")?
            .clone();

        let trait_definition = resolved_trait.definition(context)?;

        let mut inner = ResolvedTraitImplInner {
            type_: self_type.clone(),
            trait_instance: trait_instance.clone(),
            trait_: trait_definition,
            generics: generics.clone(),
            items: Vec::new(),
            syn_item: syn_item.clone(),
        };

        let mut remaining_trait_items = trait_instance.trait_.items().to_vec();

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
                            "method `{}` is not a member of trait `{}`",
                            item.sig.ident,
                            trait_instance.trait_.ident()
                        );
                    }

                    // TODO: check conformance to trait
                    match MethodDefinition::parse(
                        context,
                        impl_scope_path,
                        inner.generics.bounds().clone(),
                        self_type,
                        Arc::new(item.clone()),
                    ) {
                        Ok(method) => inner.items.push(TraitImplItemDefinition::Method(method)),
                        Err(error) => tracing::trace!(?error, "failed to parse trait impl method"),
                    }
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
                            "const `{}` is not a member of trait `{}`",
                            item.ident,
                            trait_instance.trait_.ident()
                        );
                    }

                    // TODO: check conformance to trait
                    match ConstDefinition::parse_impl(
                        context,
                        impl_scope_path,
                        self_type,
                        generics.clone(),
                        item,
                    ) {
                        Ok(const_) => inner.items.push(TraitImplItemDefinition::Const(const_)),
                        Err(error) => tracing::trace!(?error, "failed to parse trait impl const"),
                    }
                }
                // Other items are not supported for traits yet
                _ => {}
            }
        }

        let mut missing_items = Vec::new();
        let mut mapping = IndexMap::new();
        ensure!(
            trait_instance.trait_.all_generics().len() == 1 + trait_instance.arguments.len(),
            "trait generics count mismatch"
        );
        for (from, to) in trait_instance
            .trait_
            .all_generics()
            .iter()
            .zip(once(self_type).chain(&trait_instance.arguments))
        {
            mapping.insert(from.clone(), to.clone());
        }

        for item in remaining_trait_items {
            if item.has_default {
                let item = inner
                    .trait_
                    .default_items()
                    .iter()
                    .find(|i| *i.ident() == item.ident)
                    .context("missing default item in trait definition")?;
                let item = item.instantiate_impl(&mapping, context, &syn_item.impl_token.span)?;
                inner.items.push(item);
            } else {
                missing_items.push(item);
            }
        }

        if !missing_items.is_empty() {
            // TODO: propagate trait impl parse errors to ui
            bail!(
                "not all trait items implemented, missing: {:?}",
                missing_items
            );
        }
        Ok(Self(Arc::new(inner)))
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

    pub fn generics(&self) -> &GenericParams {
        &self.0.generics
    }

    pub fn items(&self) -> &[TraitImplItemDefinition] {
        &self.0.items
    }

    pub fn item(&self, ident: &Ident) -> anyhow::Result<&TraitImplItemDefinition> {
        self.0
            .items
            .iter()
            .find(|item| item.ident() == ident)
            .context("item not found by name in trait impl")
    }

    pub fn instantiate(
        &self,
        mapping: &IndexMap<GenericTypeParameter, Type>,
        context: &InterpreterContext,
        span: &Span,
    ) -> anyhow::Result<ResolvedTraitImpl> {
        if mapping.is_empty() && self.0.generics.params().is_empty() {
            return Ok(self.clone());
        }

        let generics = self.0.generics.substitute_params(mapping, context, span)?;

        let mut items = Vec::new();
        for item in &self.0.items {
            match item {
                TraitImplItemDefinition::Method(method) => {
                    items.push(TraitImplItemDefinition::Method(
                        method.instantiate_impl(mapping, context, span)?,
                    ));
                }
                TraitImplItemDefinition::Const(const_) => {
                    // TODO: do consts need instantiation?
                    items.push(TraitImplItemDefinition::Const(const_.clone()));
                }
            }
        }

        let inner = ResolvedTraitImplInner {
            type_: self.0.type_.substitute_params(mapping),
            trait_instance: self.0.trait_instance.substitute_params(mapping),
            trait_: self.0.trait_.clone(),
            generics,
            items,
            syn_item: self.0.syn_item.clone(),
        };
        Ok(Self(Arc::new(inner)))
    }

    pub fn method(&self, ident: &Ident) -> anyhow::Result<&MethodDefinition> {
        self.item(ident)?
            .as_method()
            .context("item is not a method")
    }

    pub fn method_mut(&mut self, name: &str) -> anyhow::Result<&mut MethodDefinition> {
        let this = Arc::make_mut(&mut self.0);
        this.items
            .iter_mut()
            .find(|m| m.ident() == name)
            .with_context(|| {
                format!(
                    "no method {:?} in impl {} for {}",
                    name,
                    this.type_,
                    this.trait_.syn_item().ident
                )
            })?
            .as_method_mut()
            .with_context(|| {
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
}

/// A trait implementation.
///
/// A `TraitImpl` is created and registered during impl registration phase.
/// It can be used later at execution stage to obtain a `ResolvedTraitImpl`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TraitImpl(#[serde(with = "serde_rc")] Arc<TraitImplInner>);

impl TraitImpl {
    pub fn parse(
        context: &InterpreterContext,
        impl_scope_path: &ScopePath,
        item: Arc<syn::ItemImpl>,
    ) -> anyhow::Result<Self> {
        let generics = context.scopes.get(impl_scope_path)?.generics.clone();
        let self_type = syn_type_to_type(
            context,
            impl_scope_path,
            &item.self_ty,
            PathContext::Declaration,
        )?;
        let (negative, trait_path, _for) = item.trait_.as_ref().context("expected trait impl")?;
        if negative.is_some() {
            bail!("unsupported negative trait impl");
        }
        let trait_instance = resolve_path_as_trait(
            context,
            impl_scope_path,
            trait_path,
            &self_type,
            PathContext::Declaration,
        )?;

        let mut remaining_trait_items = trait_instance.trait_.items().to_vec();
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
                            "const `{}` is not a member of trait `{}`",
                            item.ident,
                            trait_instance.trait_.ident()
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
                            "method `{}` is not a member of trait `{}`",
                            item.sig.ident,
                            trait_instance.trait_.ident()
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
                // Unimplemented.
                _ => {}
            }
        }

        let mut missing_items = Vec::new();
        for item in remaining_trait_items {
            if item.has_default {
                // TODO: merge kind types?
                items.push(TraitImplItemInfo {
                    ident: item.ident,
                    use_default: true,
                    kind: match item.kind {
                        TraitItemItemKind::Method {
                            has_receiver_argument,
                            ..
                        } => TraitImplItemKind::Method {
                            has_receiver_argument,
                        },
                        TraitItemItemKind::Const { .. } => TraitImplItemKind::Const,
                    },
                });
            } else {
                missing_items.push(item);
            }
        }

        if !missing_items.is_empty() {
            // TODO: propagate trait impl parse errors to ui
            bail!(
                "not all trait items implemented, missing: {:?}",
                missing_items
            );
        }

        Ok(Self(Arc::new(TraitImplInner {
            impl_scope_path: Some(impl_scope_path.clone()),
            generics,
            self_type,
            trait_instance,
            syn_item: Some(item.clone()),
            items,
            resolved: Arc::new(Mutex::new(None)),
        })))
    }

    pub fn resolved(&self, context: &InterpreterContext) -> anyhow::Result<ResolvedTraitImpl> {
        let lock = self.resolved_mut(context)?;
        Ok(lock.clone())
    }

    pub fn resolved_mut(
        &self,
        context: &InterpreterContext,
    ) -> anyhow::Result<MappedMutexGuard<'_, ResolvedTraitImpl>> {
        let mut lock = self.0.resolved.lock();
        if lock.is_some() {
            return Ok(MutexGuard::map(lock, as_mut_unwrap));
        }
        let resolved = ResolvedTraitImpl::parse(
            context,
            self.0
                .impl_scope_path
                .as_ref()
                .context("cannot resolve built-in trait impl")?,
            &self.0.trait_instance,
            &self.0.self_type,
            self.0
                .syn_item
                .as_ref()
                .context("cannot resolve built-in trait impl")?
                .clone(),
        )?;

        *lock = Some(resolved.clone());
        Ok(MutexGuard::map(lock, as_mut_unwrap))
    }

    pub fn self_type(&self) -> &Type {
        &self.0.self_type
    }

    pub fn trait_instance(&self) -> &TraitInstance {
        &self.0.trait_instance
    }

    pub fn trait_path(&self) -> &TraitPath {
        self.0.trait_instance.trait_.trait_path()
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

    pub fn generics(&self) -> &[GenericTypeParameter] {
        &self.0.generics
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

fn as_mut_unwrap<T>(value: &mut Option<T>) -> &mut T {
    value.as_mut().unwrap()
}
