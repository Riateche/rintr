use {
    crate::{
        Error, ErrorId, ScopePath,
        context::InterpreterContext,
        definitions::{
            Bounds, ConstDefinition, ImplItemDefinition, ImplItemDefinitionOrError,
            MethodDefinition, TypeParameter, TypeParameters, as_mut_unwrap,
        },
        error::ErrorLevel,
        executor::{parse_visibility, syn_type_to_type},
        name_resolver::PathContext,
        namespace::Visibility,
        type_::Type,
    },
    anyhow::Context,
    indexmap::IndexMap,
    parking_lot::{MappedMutexGuard, Mutex, MutexGuard},
    proc_macro2::Span,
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

#[derive(Debug, Serialize, Deserialize)]
struct InherentImplInner {
    impl_scope_path: Option<ScopePath>,
    /// Type parameters declared in `impl<...>`.
    type_params: Vec<TypeParameter>,
    /// Type on which the `impl` is defined.
    self_type: Type,
    items: Vec<InherentImplItemInfo>,
    #[serde(with = "serde_rc")]
    syn_item: Option<Arc<syn::ItemImpl>>,
    #[serde(with = "serde_rc")]
    resolved: Arc<Mutex<Option<ResolvedInherentImpl>>>,
}

/// Inherent `impl` block (i.e. not a trait impl).
///
/// An `InherentImpl` is created and registered during impl registration phase.
/// It can be used later at execution stage to obtain a `ResolvedImpl`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InherentImpl(#[serde(with = "serde_rc")] Arc<InherentImplInner>);

impl InherentImpl {
    pub fn parse(
        context: &InterpreterContext,
        impl_scope_path: &ScopePath,
        item: Arc<syn::ItemImpl>,
        error_level: ErrorLevel,
    ) -> anyhow::Result<Self> {
        let impl_generics = context.scopes.get(impl_scope_path)?.type_params.clone();
        let self_type = syn_type_to_type(
            context,
            impl_scope_path,
            &item.self_ty,
            PathContext::Declaration,
            error_level,
        )?;

        let mut items = Vec::new();
        for impl_item in &item.items {
            match impl_item {
                syn::ImplItem::Const(item) => {
                    let visibility = parse_visibility(
                        context,
                        impl_scope_path,
                        &item.vis,
                        error_level,
                    )
                    .map_err(|e| {
                        Error::from_anyhow(e, ErrorId::IncorrectVisibility, &item.vis, error_level)
                    });

                    items.push(InherentImplItemInfo {
                        visibility,
                        ident: item.ident.clone(),
                        kind: InherentImplItemKind::Const,
                    });
                }
                syn::ImplItem::Fn(item) => {
                    let visibility = parse_visibility(
                        context,
                        impl_scope_path,
                        &item.vis,
                        error_level,
                    )
                    .map_err(|e| {
                        Error::from_anyhow(e, ErrorId::IncorrectVisibility, &item.vis, error_level)
                    });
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
            type_params: impl_generics,
            self_type,
            syn_item: Some(item.clone()),
            items,
            resolved: Arc::new(Mutex::new(None)),
        })))
    }

    pub fn resolved(
        &self,
        context: &InterpreterContext,
        error_level: ErrorLevel,
    ) -> anyhow::Result<ResolvedInherentImpl> {
        let lock = self.resolved_mut(context, error_level)?;
        Ok(lock.clone())
    }

    pub fn resolved_mut(
        &self,
        context: &InterpreterContext,
        error_level: ErrorLevel,
    ) -> anyhow::Result<MappedMutexGuard<'_, ResolvedInherentImpl>> {
        let mut lock = self.0.resolved.lock();
        if lock.is_some() {
            return Ok(MutexGuard::map(lock, as_mut_unwrap));
        }
        let resolved = ResolvedInherentImpl::parse(
            context,
            self.0
                .impl_scope_path
                .as_ref()
                .context("cannot resolve built-in impl")?,
            &self.0.self_type,
            self.0
                .syn_item
                .as_ref()
                .context("cannot resolve built-in impl")?
                .clone(),
            error_level,
        )?;

        *lock = Some(resolved.clone());
        Ok(MutexGuard::map(lock, as_mut_unwrap))
    }

    pub fn self_type(&self) -> &Type {
        &self.0.self_type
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

    pub fn type_params(&self) -> &[TypeParameter] {
        &self.0.type_params
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ResolvedInherentImplInner {
    /// Type on which the `impl` is defined.
    self_type: Type,
    /// Type parameters and bounds defined on the `impl` block,
    /// as well as current values substituted in this `ResolvedImpl` instance
    /// of the `impl`.
    type_params: TypeParameters,
    items: Vec<ImplItemDefinitionOrError>,
    #[serde(with = "serde_rc")]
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
        context: &InterpreterContext,
        impl_scope_path: &ScopePath,
        self_type: &Type,
        syn_item: Arc<syn::ItemImpl>,
        error_level: ErrorLevel,
    ) -> anyhow::Result<Self> {
        let type_params = context.scopes.get(impl_scope_path)?.type_params.clone();
        let bounds = Bounds::parse(context, impl_scope_path, &syn_item.generics, error_level)?;
        let type_params = TypeParameters::new(type_params, bounds);

        let mut inner = ResolvedInherentImplInner {
            self_type: self_type.clone(),
            type_params: type_params.clone(),
            items: Vec::new(),
            syn_item: syn_item.clone(),
        };

        for item in &syn_item.items {
            match item {
                syn::ImplItem::Fn(item) => {
                    match MethodDefinition::parse(
                        context,
                        impl_scope_path,
                        type_params.clone(),
                        self_type,
                        Arc::new(item.clone()),
                        error_level,
                    ) {
                        Ok(method) => inner.items.push(ImplItemDefinition::Method(method).into()),
                        Err(error) => {
                            tracing::trace!(?error, "failed to parse impl method");
                            inner.items.push(ImplItemDefinitionOrError::Error(
                                item.sig.ident.clone(),
                                Error::from_anyhow(
                                    error,
                                    ErrorId::SyntaxError,
                                    &item.sig.ident,
                                    error_level,
                                ),
                            ));
                        }
                    }
                }
                syn::ImplItem::Const(item) => {
                    match ConstDefinition::parse_impl(
                        context,
                        impl_scope_path,
                        self_type,
                        type_params.clone(),
                        item,
                        error_level,
                    ) {
                        Ok(const_) => inner.items.push(ImplItemDefinition::Const(const_).into()),
                        Err(error) => {
                            tracing::trace!(?error, "failed to parse impl const");
                            inner.items.push(ImplItemDefinitionOrError::Error(
                                item.ident.clone(),
                                Error::from_anyhow(
                                    error,
                                    ErrorId::SyntaxError,
                                    &item.ident,
                                    error_level,
                                ),
                            ));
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

    pub fn item(&self, ident: &Ident) -> anyhow::Result<&ImplItemDefinition> {
        self.0
            .items
            .iter()
            .find(|item| item.ident() == ident)
            .context("item not found by name in trait impl")?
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
    ) -> anyhow::Result<ResolvedInherentImpl> {
        if mapping.is_empty() && self.0.type_params.params().is_empty() {
            return Ok(self.clone());
        }

        let type_params =
            self.0
                .type_params
                .substitute_params(context, span, mapping, error_level)?;

        let mut items = Vec::new();
        for item in &self.0.items {
            let new_item: ImplItemDefinitionOrError = match item {
                ImplItemDefinitionOrError::Definition(item) => match item {
                    ImplItemDefinition::Method(method) => {
                        match method.substitute_params(context, span, mapping, error_level) {
                            Ok(new_method) => ImplItemDefinition::Method(new_method).into(),
                            Err(err) => ImplItemDefinitionOrError::Error(
                                method.ident().clone(),
                                Error::from_anyhow(
                                    err,
                                    ErrorId::SyntaxError,
                                    &method.ident(),
                                    error_level,
                                ),
                            ),
                        }
                    }
                    ImplItemDefinition::Const(const_) => {
                        match const_.substitute_params(context, span, mapping, error_level) {
                            Ok(new_const) => ImplItemDefinition::Const(new_const).into(),
                            Err(err) => ImplItemDefinitionOrError::Error(
                                const_.ident().clone(),
                                Error::from_anyhow(
                                    err,
                                    ErrorId::SyntaxError,
                                    &const_.ident(),
                                    error_level,
                                ),
                            ),
                        }
                    }
                    ImplItemDefinition::Type(type_definition) => {
                        match type_definition.substitute_params(context, span, mapping, error_level)
                        {
                            Ok(new_definition) => ImplItemDefinition::Type(new_definition).into(),
                            Err(err) => ImplItemDefinitionOrError::Error(
                                type_definition.ident().clone(),
                                Error::from_anyhow(
                                    err,
                                    ErrorId::SyntaxError,
                                    &type_definition.ident(),
                                    error_level,
                                ),
                            ),
                        }
                    }
                },
                ImplItemDefinitionOrError::Error(..) => item.clone(),
            };
            items.push(new_item);
        }

        let inner = ResolvedInherentImplInner {
            self_type: self
                .0
                .self_type
                .substitute_params(context, span, mapping, error_level)?,
            type_params,
            items,
            syn_item: self.0.syn_item.clone(),
        };
        Ok(Self(Arc::new(inner)))
    }

    #[expect(dead_code)]
    pub fn method(&self, ident: &Ident) -> anyhow::Result<&MethodDefinition> {
        self.item(ident)?
            .as_method()
            .context("item is not a method")
    }

    #[expect(dead_code)]
    pub fn method_mut(&mut self, name: &str) -> anyhow::Result<&mut MethodDefinition> {
        let this = Arc::make_mut(&mut self.0);
        this.items
            .iter_mut()
            .find(|m| m.ident() == name)
            .with_context(|| format!("no method {:?} in impl {}", name, this.self_type))?
            .to_result_mut()?
            .as_method_mut()
            .with_context(|| format!("{:?} is not a method in impl {}", name, this.self_type))
    }
}
