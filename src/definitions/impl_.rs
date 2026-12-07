use {
    crate::{
        ScopePath,
        definitions::{
            ConstDefinition, ImplItemDefinition, ImplItemDefinitionOrError, ImplOrTraitInfo,
            Knowns, MethodDefinition, Parameter, Parameters, SubstitutionContext,
        },
        error::{Context, Error, ErrorId, ErrorLevel, Result},
        init_scopes::parse_visibility,
        namespace::Visibility,
        packages::Definitions,
        path_resolver::PathContext,
        scoped,
        type_::{Type, TypeParseContext, syn_type_to_type},
    },
    serde::{Deserialize, Serialize},
    std::{
        hash::{Hash, Hasher},
        sync::Arc,
    },
    syn::Ident,
};

/// Information about an inherent impl item.
///
/// This is the representation used within `InherentImpl`,
/// so it doesn't store the impl within. If you need the impl object
/// along with the item info, use `InherentImplItem` instead.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InherentImplItemInfo {
    /// Visibility of the item (or visibility parsing error for better error reporting).
    visibility: Result<Visibility, Error>,
    /// Item name.
    ident: Ident,
    /// Kind of the impl item (method or const).
    kind: InherentImplItemKind,
}

impl InherentImplItemInfo {
    pub fn ident(&self) -> &Ident {
        &self.ident
    }

    #[expect(dead_code)]
    pub fn visibility(&self) -> Result<&Visibility, &Error> {
        self.visibility.as_ref()
    }

    #[expect(dead_code)]
    pub fn kind(&self) -> InherentImplItemKind {
        self.kind
    }
}

/// Information about an inherent impl item and its parent impl.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InherentImplItem {
    /// Visibility of the item (or visibility parsing error for better error reporting).
    visibility: Result<Visibility, Error>,
    /// Item name.
    ident: Ident,
    /// Kind of the impl item (method or const).
    kind: InherentImplItemKind,
    /// Impl block that contains this item.
    /// It can be used to obtain a resolved item.
    impl_: InherentImpl,
}

impl InherentImplItem {
    pub fn new(info: InherentImplItemInfo, impl_: InherentImpl) -> Self {
        Self {
            visibility: info.visibility.clone(),
            ident: info.ident.clone(),
            kind: info.kind,
            impl_,
        }
    }

    pub fn description_for_error(&self) -> String {
        match &self.kind {
            InherentImplItemKind::Method => format!("method `{}`", self.ident),
            InherentImplItemKind::Const => format!("const `{}`", self.ident),
        }
    }

    pub fn visibility(&self) -> Result<&Visibility, &Error> {
        self.visibility.as_ref()
    }

    pub fn ident(&self) -> &Ident {
        &self.ident
    }

    #[expect(dead_code)]
    pub fn kind(&self) -> InherentImplItemKind {
        self.kind
    }

    pub fn impl_(&self) -> &InherentImpl {
        &self.impl_
    }
}

/// Kind of an inherent impl item.
///
/// Types in inherent impls are unstable and unsupported.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub enum InherentImplItemKind {
    Method,
    Const,
}

#[derive(derive_more::Debug, Serialize, Deserialize)]
struct InherentImplInner {
    impl_scope_path: Option<ScopePath>,
    /// Type parameters declared in `impl<...>`.
    params: Vec<Parameter>,
    /// Type on which the `impl` is defined.
    self_type: Type,
    items: Vec<InherentImplItemInfo>,
    #[serde(with = "serde_rc")]
    #[debug(skip)]
    syn_item: Option<Arc<syn::ItemImpl>>,
    /// Scopes and bodies of the block's items, as built by scope initialization.
    ///
    /// `None` for a built-in impl, which has no syntax and so no bodies.
    #[serde(with = "serde_rc")]
    scoped_items: Option<Arc<scoped::AssociatedItems>>,
}

/// Inherent `impl` block (i.e. not a trait impl).
///
/// An `InherentImpl` is created and registered during impl registration phase.
/// It can be used later at execution stage to obtain a `ResolvedImpl`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InherentImpl(#[serde(with = "serde_rc")] Arc<InherentImplInner>);

impl InherentImpl {
    pub fn parse(
        context: Definitions<'_>,
        impl_scope_path: &ScopePath,
        item: Arc<syn::ItemImpl>,
        scoped_items: Arc<scoped::AssociatedItems>,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        let impl_params = context.item_graph.scope(impl_scope_path)?.params.clone();
        let self_type = syn_type_to_type(
            context,
            impl_scope_path,
            &item.self_ty,
            PathContext::Regular,
            // Self-type should be parse-able without use of bounds.
            &Knowns::EMPTY,
            &mut TypeParseContext::default(),
            error_level,
        )?;

        let mut items = Vec::new();
        for impl_item in &item.items {
            match impl_item {
                syn::ImplItem::Const(item) => {
                    let visibility = parse_visibility(
                        context.item_graph,
                        impl_scope_path,
                        &item.vis,
                        error_level,
                    );

                    items.push(InherentImplItemInfo {
                        visibility,
                        ident: item.ident.clone(),
                        kind: InherentImplItemKind::Const,
                    });
                }
                syn::ImplItem::Fn(item) => {
                    let visibility = parse_visibility(
                        context.item_graph,
                        impl_scope_path,
                        &item.vis,
                        error_level,
                    );
                    items.push(InherentImplItemInfo {
                        visibility,
                        ident: item.sig.ident.clone(),
                        kind: InherentImplItemKind::Method,
                    });
                }
                syn::ImplItem::Type(item) => {
                    tracing::trace!(
                        "inherent associated types are unstable (`{}` in `{}`)",
                        item.ident,
                        self_type
                    );
                }
                syn::ImplItem::Macro(_) | syn::ImplItem::Verbatim(_) | _ => {}
            }
        }

        Ok(Self(Arc::new(InherentImplInner {
            impl_scope_path: Some(impl_scope_path.clone()),
            params: impl_params,
            self_type,
            syn_item: Some(item.clone()),
            scoped_items: Some(scoped_items),
            items,
        })))
    }

    pub fn resolved(
        &self,
        context: Definitions<'_>,
        error_level: ErrorLevel,
    ) -> Result<ResolvedInherentImpl> {
        let path = self.scope_path(error_level)?;
        context
            .package_caches(path.package_id())?
            .inherent_impls
            .get_or_compute(
                path,
                || self.cyclic_definition_error(error_level),
                || self.parse_resolved(context, path, error_level),
            )
    }

    fn cyclic_definition_error(&self, error_level: ErrorLevel) -> Error {
        let message = format!(
            "cannot resolve `impl` block for `{}` because it depends on itself",
            self.0.self_type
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
            .context(error_level, "cannot resolve built-in impl")
    }

    fn parse_resolved(
        &self,
        context: Definitions<'_>,
        impl_scope_path: &ScopePath,
        error_level: ErrorLevel,
    ) -> Result<ResolvedInherentImpl> {
        ResolvedInherentImpl::parse(
            context,
            impl_scope_path,
            &self.0.self_type,
            self.0
                .syn_item
                .as_ref()
                .context(error_level, "cannot resolve built-in impl")?
                .clone(),
            self.0
                .scoped_items
                .as_ref()
                .context(error_level, "cannot resolve built-in impl")?,
            error_level,
        )
    }

    pub fn self_type(&self) -> &Type {
        &self.0.self_type
    }

    pub fn impl_scope_path(&self) -> Option<&ScopePath> {
        self.0.impl_scope_path.as_ref()
    }

    pub fn syn_item(&self) -> Option<&Arc<syn::ItemImpl>> {
        self.0.syn_item.as_ref()
    }

    pub fn items_info(&self) -> &[InherentImplItemInfo] {
        &self.0.items
    }

    #[expect(dead_code)]
    pub fn has_item(&self, ident: &Ident) -> bool {
        self.0.items.iter().any(|item| &item.ident == ident)
    }

    pub fn item(&self, ident: &Ident) -> Option<InherentImplItem> {
        self.0
            .items
            .iter()
            .find(|item| &item.ident == ident)
            .map(|item| InherentImplItem::new(item.clone(), self.clone()))
    }

    #[expect(dead_code)]
    pub fn has_method(&self, ident: &Ident) -> bool {
        self.0
            .items
            .iter()
            .any(|m| &m.ident == ident && matches!(m.kind, InherentImplItemKind::Method))
    }

    pub fn params(&self) -> &[Parameter] {
        &self.0.params
    }
}

#[derive(derive_more::Debug, Clone, Serialize, Deserialize)]
struct ResolvedInherentImplInner {
    /// Type on which the `impl` is defined.
    self_type: Type,
    /// Type parameters and bounds defined on the `impl` block,
    /// as well as current values substituted in this `ResolvedImpl` instance
    /// of the `impl`.
    type_params: Parameters,
    items: Vec<ImplItemDefinitionOrError>,
    #[serde(with = "serde_rc")]
    #[debug(skip)]
    syn_item: Arc<syn::ItemImpl>,
}

/// An inherent impl block with resolved types (not a trait impl).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ResolvedInherentImpl(#[serde(with = "serde_rc")] Arc<ResolvedInherentImplInner>);

impl PartialEq for ResolvedInherentImpl {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}
impl Eq for ResolvedInherentImpl {}
impl Hash for ResolvedInherentImpl {
    fn hash<H: Hasher>(&self, state: &mut H) {
        Arc::as_ptr(&self.0).hash(state);
    }
}

impl ResolvedInherentImpl {
    pub fn parse(
        context: Definitions<'_>,
        impl_scope_path: &ScopePath,
        self_type: &Type,
        syn_item: Arc<syn::ItemImpl>,
        scoped_items: &scoped::AssociatedItems,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        let type_params = context.item_graph.scope(impl_scope_path)?.params.clone();
        // Impls don't inherit knowns from outer items.
        let bounds = context.scope_bounds(impl_scope_path, &Knowns::EMPTY, error_level)?;
        let params = Parameters::new(type_params, bounds);
        let knowns = params
            .bounds()
            .clone()
            .with_item_bounds(context, &Knowns::EMPTY, error_level)
            .into_knowns();

        let mut inner = ResolvedInherentImplInner {
            self_type: self_type.clone(),
            type_params: params.clone(),
            items: Vec::new(),
            syn_item: syn_item.clone(),
        };

        let impl_info = ImplOrTraitInfo {
            self_type,
            trait_instance: None,
            params: &params,
            knowns: &knowns,
        };
        for item in &syn_item.items {
            match item {
                syn::ImplItem::Fn(item) => {
                    match MethodDefinition::parse(
                        context,
                        &impl_info,
                        Arc::new(item.clone()),
                        scoped_fn(scoped_items, &item.sig.ident, error_level)?,
                        error_level,
                    ) {
                        Ok(method) => inner.items.push(ImplItemDefinition::Method(method).into()),
                        Err(error) => {
                            tracing::trace!(?error, "failed to parse impl method");
                            inner.items.push(ImplItemDefinitionOrError::Error(
                                item.sig.ident.clone(),
                                error,
                            ));
                        }
                    }
                }
                syn::ImplItem::Const(item) => {
                    match ConstDefinition::parse_in_impl(
                        context,
                        impl_scope_path,
                        &impl_info,
                        item,
                        scoped_const_body(scoped_items, &item.ident, error_level)?,
                        error_level,
                    ) {
                        Ok(const_) => inner.items.push(ImplItemDefinition::Const(const_).into()),
                        Err(error) => {
                            tracing::trace!(?error, "failed to parse impl const");
                            inner
                                .items
                                .push(ImplItemDefinitionOrError::Error(item.ident.clone(), error));
                        }
                    }
                }
                syn::ImplItem::Type(item) => {
                    tracing::trace!(
                        "inherent associated types are unstable (`{}` in `{}`)",
                        item.ident,
                        self_type
                    );
                }
                syn::ImplItem::Macro(_) | syn::ImplItem::Verbatim(_) | _ => {}
            }
        }

        Ok(Self(Arc::new(inner)))
    }

    #[expect(dead_code)]
    pub fn self_type(&self) -> &Type {
        &self.0.self_type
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
    #[expect(dead_code)]
    pub fn substitute_params(
        &self,
        context: SubstitutionContext<'_>,
    ) -> Result<ResolvedInherentImpl> {
        if context.mapping.is_empty() && self.0.type_params.params().is_empty() {
            return Ok(self.clone());
        }

        let params = self.0.type_params.substitute_params(context)?;
        let knowns = params.bounds().to_knowns().with(context.knowns.clone());
        let context = context.with_knowns(&knowns);

        let mut items = Vec::new();
        for item in &self.0.items {
            let new_item: ImplItemDefinitionOrError = match item {
                ImplItemDefinitionOrError::Definition(item) => match item {
                    ImplItemDefinition::Method(method) => match method.substitute_params(context) {
                        Ok(new_method) => ImplItemDefinition::Method(new_method).into(),
                        Err(err) => ImplItemDefinitionOrError::Error(method.ident().clone(), err),
                    },
                    ImplItemDefinition::Const(const_) => match const_.substitute_params(context) {
                        Ok(new_const) => ImplItemDefinition::Const(new_const).into(),
                        Err(err) => ImplItemDefinitionOrError::Error(const_.ident().clone(), err),
                    },
                    ImplItemDefinition::Type(type_definition) => {
                        match type_definition.substitute_params(context) {
                            Ok(new_definition) => ImplItemDefinition::Type(new_definition).into(),
                            Err(err) => ImplItemDefinitionOrError::Error(
                                type_definition.ident().clone(),
                                err,
                            ),
                        }
                    }
                },
                ImplItemDefinitionOrError::Error(..) => item.clone(),
            };
            items.push(new_item);
        }

        let inner = ResolvedInherentImplInner {
            self_type: self.0.self_type.substitute_params(context)?,
            type_params: params,
            items,
            syn_item: self.0.syn_item.clone(),
        };
        Ok(Self(Arc::new(inner)))
    }

    #[expect(dead_code)]
    pub fn method(&self, ident: &Ident) -> Result<&MethodDefinition> {
        self.item(ident)?
            .as_method()
            .context(ErrorLevel::Detailed, "item is not a method")
    }

    #[expect(dead_code)]
    pub fn method_mut(&mut self, name: &str) -> Result<&mut MethodDefinition> {
        let this = Arc::make_mut(&mut self.0);
        this.items
            .iter_mut()
            .find(|m| m.ident() == name)
            .with_context(ErrorLevel::Detailed, || {
                format!("no method {:?} in impl {}", name, this.self_type)
            })?
            .to_result_mut()?
            .as_method_mut()
            .with_context(ErrorLevel::Detailed, || {
                format!("{:?} is not a method in impl {}", name, this.self_type)
            })
    }
}

/// The scope and body scope initialization built for the associated function named `ident`.
///
/// Missing means the two stages disagree about the block's items, which is a bug in the
/// builder rather than anything a user wrote.
pub(super) fn scoped_fn<'a>(
    items: &'a scoped::AssociatedItems,
    ident: &syn::Ident,
    error_level: ErrorLevel,
) -> Result<&'a scoped::AssociatedFn> {
    items.fn_(ident).with_context(error_level, || {
        format!("no scope was built for associated function `{ident}`")
    })
}

/// The initializer scope initialization built for the associated const named `ident`.
///
/// Missing means the two stages disagree about the block's items, which is a bug in the
/// builder rather than anything a user wrote.
pub(super) fn scoped_const_body(
    items: &scoped::AssociatedItems,
    ident: &syn::Ident,
    error_level: ErrorLevel,
) -> Result<Arc<scoped::Expr>> {
    items.const_(ident).cloned().with_context(error_level, || {
        format!("no scoped body was built for associated const `{ident}`")
    })
}
