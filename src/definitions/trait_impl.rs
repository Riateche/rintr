use {
    crate::{
        bail,
        context::InterpreterContext,
        definitions::{
            ConstDefinition, ImplItemDefinition, ImplItemDefinitionOrError, MethodDefinition,
            TraitDefinition, TraitInstance, TraitPath, TypeParameter, TypeParameters,
            as_mut_unwrap, bounds::Bounds,
        },
        ensure,
        error::{Context, ErrorLevel, Result},
        namespace::NamespaceKind,
        path_resolver::{PathContext, resolve_path_as_trait},
        scope_path::{ScopePath, ScopePathComponent},
        type_::Type,
        type_inference::syn_type_to_type,
    },
    derivative::Derivative,
    foldhash::HashSet,
    indexmap::IndexMap,
    parking_lot::{MappedMutexGuard, Mutex, MutexGuard},
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
    std::{
        cell::RefCell,
        hash::{Hash, Hasher},
        iter::once,
        sync::Arc,
    },
    syn::Ident,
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

#[derive(Debug, Serialize, Deserialize)]
struct TraitImplInner {
    impl_scope_path: Option<ScopePath>,
    /// Type parameters declared in `impl<...>`.
    type_params: Vec<TypeParameter>,
    /// Type on which the `impl` is defined.
    self_type: Type,
    /// Implemented trait and its generic parameters.
    trait_instance: TraitInstance,
    items: Vec<TraitImplItemInfo>,
    #[serde(with = "serde_rc")]
    syn_item: Option<Arc<syn::ItemImpl>>,
    #[serde(with = "serde_rc")]
    resolved: Arc<Mutex<Option<ResolvedTraitImpl>>>,
}

/// A trait implementation.
///
/// A `TraitImpl` is created and registered during impl registration phase.
/// It can be used later at execution stage to obtain a `ResolvedTraitImpl`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TraitImpl(#[serde(with = "serde_rc")] Arc<TraitImplInner>);

thread_local! {
    static CURRENTLY_RESOLVING_TRAIT_IMPLS: RefCell<HashSet<TraitImpl>> = RefCell::new(HashSet::default());
}

impl TraitImpl {
    pub fn parse(
        context: &InterpreterContext,
        impl_scope_path: &ScopePath,
        item: Arc<syn::ItemImpl>,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        let type_params = context.scopes.get(impl_scope_path)?.type_params.clone();
        let self_type = syn_type_to_type(
            context,
            impl_scope_path,
            &item.self_ty,
            PathContext::Regular,
            error_level,
        )?;
        let (negative, trait_path, _for) = item
            .trait_
            .as_ref()
            .context(error_level, "expected trait impl")?;
        if negative.is_some() {
            bail!(error_level, "unsupported negative trait impl");
        }
        let trait_instance = resolve_path_as_trait(
            context,
            impl_scope_path,
            trait_path,
            &self_type,
            PathContext::Regular,
            error_level,
        )?;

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
            type_params,
            self_type,
            trait_instance,
            syn_item: Some(item.clone()),
            items,
            resolved: Arc::new(Mutex::new(None)),
        })))
    }

    pub fn resolved(
        &self,
        context: &InterpreterContext,
        error_level: ErrorLevel,
    ) -> Result<ResolvedTraitImpl> {
        tracing::trace!(
            "parse impl {} for {}",
            &self.0.trait_instance,
            &self.0.self_type
        );
        // if !CURRENTLY_RESOLVING_TRAIT_IMPLS
        //     .with(|current| current.borrow_mut().insert(self.clone()))
        // {
        //     bail!(
        //         error_level,
        //         format!(
        //             "already resolving `impl {} for {}`",
        //             &self.0.trait_instance, &self.0.self_type
        //         )
        //     );
        // }
        // defer! {
        //     CURRENTLY_RESOLVING_TRAIT_IMPLS
        //         .with(|current| current.borrow_mut().remove(self));
        // }
        ResolvedTraitImpl::parse(
            &self.0.resolved,
            context,
            self.0
                .impl_scope_path
                .as_ref()
                .context(error_level, "cannot resolve built-in trait impl")?,
            &self.0.trait_instance,
            &self.0.self_type,
            self.0
                .syn_item
                .as_ref()
                .context(error_level, "cannot resolve built-in trait impl")?
                .clone(),
            error_level,
        )
    }

    pub fn resolved_mut(
        &self,
        context: &InterpreterContext,
        error_level: ErrorLevel,
    ) -> Result<MappedMutexGuard<'_, ResolvedTraitImpl>> {
        let _ = self.resolved(context, error_level)?;
        Ok(MutexGuard::map(self.0.resolved.lock(), as_mut_unwrap))
    }

    pub fn self_type(&self) -> &Type {
        &self.0.self_type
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

    pub fn type_params(&self) -> &[TypeParameter] {
        &self.0.type_params
    }

    #[expect(dead_code)]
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
    type_params: TypeParameters,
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
    pub context: &'a InterpreterContext,
    pub self_type: &'a Type,
    pub trait_: &'a TraitInstance,
    pub type_scope_path: &'a ScopePath,
    pub ident: &'a Ident,
    pub syn_generics: &'a syn::Generics,
    pub syn_type: Option<&'a syn::Type>,
    pub error_level: ErrorLevel,
}

impl AssociatedTypeDefinition {
    pub fn parse(input: AssociatedTypeParseInput<'_>) -> Result<Self> {
        let AssociatedTypeParseInput {
            context,
            self_type,
            trait_,
            type_scope_path,
            ident,
            syn_generics,
            syn_type,
            error_level,
        } = input;

        let type_ = if let Some(syn_type) = syn_type {
            Some(syn_type_to_type(
                context,
                type_scope_path,
                syn_type,
                PathContext::Regular,
                error_level,
            )?)
        } else {
            None
        };
        let params = &context.scopes.get(type_scope_path)?.type_params;
        let bounds = Bounds::parse(context, type_scope_path, syn_generics, error_level)?;
        context
            .scopes
            .get(type_scope_path)?
            .set_bounds(bounds.clone());
        let type_params = TypeParameters::new(params.to_vec(), bounds.clone());
        Ok(Self(Arc::new(AssociatedTypeDefinitionInner {
            ident: ident.clone(),
            type_params,
            type_,
            self_type: self_type.clone(),
            trait_: trait_.clone(),
        })))
    }

    pub fn ident(&self) -> &Ident {
        &self.0.ident
    }

    pub fn type_params(&self) -> &TypeParameters {
        &self.0.type_params
    }

    pub fn type_(&self) -> Option<&Type> {
        self.0.type_.as_ref()
    }

    pub fn self_type(&self) -> &Type {
        &self.0.self_type
    }

    pub fn trait_(&self) -> &TraitInstance {
        &self.0.trait_
    }

    pub fn substitute_params(
        &self,
        context: &InterpreterContext,
        span: &Span,
        mapping: &IndexMap<Type, Type>,
        known_impl: Option<&(Type, TraitInstance)>,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        let inner = AssociatedTypeDefinitionInner {
            type_params: self.0.type_params.substitute_params(
                context,
                span,
                mapping,
                known_impl,
                error_level,
            )?,
            trait_: self
                .0
                .trait_
                .substitute_params(context, span, mapping, error_level)?,
            ident: self.0.ident.clone(),
            type_: self
                .0
                .type_
                .as_ref()
                .map(|t| t.substitute_params(context, span, mapping, error_level))
                .transpose()?,
            self_type: self
                .0
                .self_type
                .substitute_params(context, span, mapping, error_level)?,
        };
        Ok(Self(Arc::new(inner)))
    }
}

#[derive(Derivative, Clone, Serialize, Deserialize)]
#[derivative(Debug)]
struct ResolvedTraitImplInner {
    type_: Type,
    trait_instance: TraitInstance,
    trait_: TraitDefinition,
    generics: TypeParameters,
    items: Vec<ImplItemDefinitionOrError>,
    #[serde(with = "serde_rc")]
    #[derivative(Debug = "ignore")]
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
    pub fn parse(
        slot: &Arc<Mutex<Option<ResolvedTraitImpl>>>,
        context: &InterpreterContext,
        impl_scope_path: &ScopePath,
        trait_instance: &TraitInstance,
        self_type: &Type,
        syn_item: Arc<syn::ItemImpl>,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        let mut lock = slot.lock();
        if let Some(value) = &*lock {
            return Ok(value.clone());
        }

        let type_params = context.scopes.get(impl_scope_path)?.type_params.clone();
        let bounds = Bounds::parse(context, impl_scope_path, &syn_item.generics, error_level)?;
        context
            .scopes
            .get(impl_scope_path)?
            .set_bounds(bounds.clone());
        let type_params = TypeParameters::new(type_params, bounds);
        let trait_parent_scope_path = trait_instance
            .trait_()
            .trait_path()
            .parent_scope_path
            .clone();
        let resolved_trait = context
            .scopes
            .get(&trait_parent_scope_path)?
            .type_namespace
            .get(trait_instance.trait_().ident())
            .context(error_level, "missing trait item")?
            .kind
            .as_trait()
            .context(error_level, "expected trait item")?
            .clone();

        let trait_definition = resolved_trait.definition(context, error_level)?;

        *lock = Some(Self(Arc::new(ResolvedTraitImplInner {
            type_: self_type.clone(),
            trait_instance: trait_instance.clone(),
            trait_: trait_definition.clone(),
            generics: type_params.clone(),
            items: Vec::new(),
            syn_item: syn_item.clone(),
            is_complete: false,
        })));

        drop(lock);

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
                    type_scope_path: &type_scope_path,
                    ident: &item.ident,
                    syn_generics: &item.generics,
                    syn_type: Some(&item.ty),
                    error_level,
                }) {
                    Ok(item) => ImplItemDefinition::Type(item).into(),
                    Err(error) => {
                        tracing::trace!(?error, "failed to parse impl associated type");
                        ImplItemDefinitionOrError::Error(item.ident.clone(), error)
                    }
                };
                lock = slot.lock();
                Arc::make_mut(
                    &mut lock
                        .as_mut()
                        .context(error_level, "missing trait impl in slot")?
                        .0,
                )
                .items
                .push(item);
                drop(lock);
            }
        }

        let mut missing_items = Vec::new();
        let mut mapping = IndexMap::new();
        ensure!(
            trait_instance.trait_().all_generics().len() == 1 + trait_instance.arguments().len(),
            error_level,
            "trait generics count mismatch"
        );
        for (from, to) in trait_instance
            .trait_()
            .all_generics()
            .iter()
            .zip(once(self_type).chain(trait_instance.arguments()))
        {
            mapping.insert(Type::GenericParameter(from.clone()), to.clone());
        }

        for item in &remaining_trait_items {
            if item.kind.is_type() {
                if item.has_default {
                    let item = trait_definition
                        .items()
                        .iter()
                        .find(|i| *i.ident() == item.ident && item.has_default)
                        .context(error_level, "missing default item in trait definition")?;
                    let item = match item.substitute_params(
                        context,
                        &syn_item.impl_token.span,
                        &mapping,
                        None,
                        error_level,
                    ) {
                        Ok(item) => item.into(),
                        Err(err) => ImplItemDefinitionOrError::Error(item.ident().clone(), err),
                    };

                    lock = slot.lock();
                    Arc::make_mut(
                        &mut lock
                            .as_mut()
                            .context(error_level, "missing trait impl in slot")?
                            .0,
                    )
                    .items
                    .push(item);
                    drop(lock);
                } else {
                    missing_items.push(item.clone());
                }
            }
        }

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
                        impl_scope_path,
                        type_params.clone(),
                        self_type,
                        Arc::new(item.clone()),
                        error_level,
                    ) {
                        Ok(method) => ImplItemDefinition::Method(method).into(),
                        Err(error) => {
                            tracing::trace!(?error, "failed to parse trait impl method");
                            ImplItemDefinitionOrError::Error(item.sig.ident.clone(), error)
                        }
                    };
                    lock = slot.lock();
                    Arc::make_mut(
                        &mut lock
                            .as_mut()
                            .context(error_level, "missing trait impl in slot")?
                            .0,
                    )
                    .items
                    .push(item);
                    drop(lock);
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
                    let item = match ConstDefinition::parse_impl(
                        context,
                        impl_scope_path,
                        self_type,
                        type_params.clone(),
                        item,
                        error_level,
                    ) {
                        Ok(const_) => ImplItemDefinition::Const(const_).into(),
                        Err(error) => {
                            tracing::trace!(?error, "failed to parse impl const");
                            ImplItemDefinitionOrError::Error(item.ident.clone(), error)
                        }
                    };
                    lock = slot.lock();
                    Arc::make_mut(
                        &mut lock
                            .as_mut()
                            .context(error_level, "missing trait impl in slot")?
                            .0,
                    )
                    .items
                    .push(item);
                    drop(lock);
                }
                syn::ImplItem::Type(_) => {}
                // Other items are not supported for trait impls yet
                _ => {}
            }
        }

        for item in remaining_trait_items {
            if !item.kind.is_type() {
                if item.has_default {
                    let item = trait_definition
                        .items()
                        .iter()
                        .find(|i| *i.ident() == item.ident && item.has_default)
                        .context(error_level, "missing default item in trait definition")?;
                    let mut item = match item.substitute_params(
                        context,
                        &syn_item.impl_token.span,
                        &mapping,
                        None,
                        error_level,
                    ) {
                        Ok(item) => item.into(),
                        Err(err) => ImplItemDefinitionOrError::Error(item.ident().clone(), err),
                    };
                    if let ImplItemDefinitionOrError::Definition(item) = &mut item {
                        item.append_bounds(type_params.bounds())?;
                    }
                    lock = slot.lock();
                    Arc::make_mut(
                        &mut lock
                            .as_mut()
                            .context(error_level, "missing trait impl in slot")?
                            .0,
                    )
                    .items
                    .push(item);
                    drop(lock);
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

        lock = slot.lock();
        let impl_ = lock
            .as_mut()
            .context(error_level, "missing trait impl in slot")?;
        let inner = Arc::make_mut(&mut impl_.0);
        inner.is_complete = true;
        Ok(impl_.clone())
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

    pub fn generics(&self) -> &TypeParameters {
        &self.0.generics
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
    /// substituted according to `mapping`.
    ///
    /// Returns an error if the substitution definitely violates a bound
    /// on the `impl`'s type parameters.
    pub fn substitute_params(
        &self,
        context: &InterpreterContext,
        span: &Span,
        mapping: &IndexMap<Type, Type>,
        error_level: ErrorLevel,
    ) -> Result<ResolvedTraitImpl> {
        if mapping.is_empty() && self.0.generics.params().is_empty() {
            return Ok(self.clone());
        }

        let generics =
            self.0
                .generics
                .substitute_params(context, span, mapping, None, error_level)?;

        let new_self_type = self
            .0
            .type_
            .substitute_params(context, span, mapping, error_level)?;
        let new_trait_instance =
            self.0
                .trait_instance
                .substitute_params(context, span, mapping, error_level)?;

        // The previous `substitute_params` calls already verified bound requirements
        // of the current trait impl. By providing `known_impl` argument to the items' `substitute_params`,
        // we tell `Bounds::substitute_params` within the items to skip the trait impl check.
        // Otherwise, it would try to resolve the current impl recursively, resulting in stack overflow.
        let known_impl = (new_self_type.clone(), new_trait_instance.clone());

        let mut items = Vec::new();
        for item in &self.0.items {
            let new_item: ImplItemDefinitionOrError = match item {
                ImplItemDefinitionOrError::Definition(item) => {
                    match item.substitute_params(
                        context,
                        span,
                        mapping,
                        Some(&known_impl),
                        error_level,
                    ) {
                        Ok(item) => item.into(),
                        Err(err) => ImplItemDefinitionOrError::Error(item.ident().clone(), err),
                    }
                }
                ImplItemDefinitionOrError::Error(..) => item.clone(),
            };
            items.push(new_item);
        }

        let inner = ResolvedTraitImplInner {
            type_: new_self_type,
            trait_instance: new_trait_instance,
            trait_: self.0.trait_.clone(),
            generics,
            items,
            syn_item: self.0.syn_item.clone(),
            is_complete: self.0.is_complete,
        };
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
}
