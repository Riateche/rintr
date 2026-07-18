use {
    crate::{
        Error, ErrorId, ScopePath,
        context::InterpreterContext,
        definitions::{
            Bounds, ConstDefinition, ConstItem, ConstItemKind, GenericParams, GenericTypeParameter,
            ImplItemDefinition, InherentImplItem, InherentImplItemInfo, InherentImplItemKind,
            MethodDefinition, MethodItem,
        },
        executor::{parse_visibility, syn_type_to_type},
        name_resolver::PathContext,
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

#[derive(Debug, Serialize, Deserialize)]
struct ImplInner {
    impl_scope_path: Option<ScopePath>,
    generics: Vec<GenericTypeParameter>,
    self_type: Type,
    items: Vec<InherentImplItemInfo>,
    #[serde(with = "serde_rc")]
    syn_item: Option<Arc<syn::ItemImpl>>,
    #[serde(with = "serde_rc")]
    resolved: Arc<Mutex<Option<ResolvedImpl>>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Impl(#[serde(with = "serde_rc")] Arc<ImplInner>);

impl Impl {
    pub fn parse(
        context: &InterpreterContext,
        impl_scope_path: &ScopePath,
        item: Arc<syn::ItemImpl>,
    ) -> anyhow::Result<Self> {
        let impl_generics = context.scopes.get(impl_scope_path)?.generics.clone();
        let self_type = syn_type_to_type(
            context,
            impl_scope_path,
            &item.self_ty,
            PathContext::Declaration,
        )?;

        let mut items = Vec::new();
        for impl_item in &item.items {
            match impl_item {
                syn::ImplItem::Const(item) => {
                    let visibility =
                        parse_visibility(context, impl_scope_path, &item.vis).map_err(|e| {
                            Error::from_anyhow(e, ErrorId::IncorrectVisibility, &item.vis)
                        });
                    let item = ConstItem::new(
                        impl_scope_path.clone(),
                        ConstItemKind::Impl {
                            item: Arc::new(item.clone()),
                        },
                    );

                    items.push(InherentImplItemInfo {
                        visibility,
                        impl_generics: impl_generics.clone(),
                        self_type: self_type.clone(),
                        kind: InherentImplItemKind::Const(item),
                    });
                }
                syn::ImplItem::Fn(item) => {
                    let visibility =
                        parse_visibility(context, impl_scope_path, &item.vis).map_err(|e| {
                            Error::from_anyhow(e, ErrorId::IncorrectVisibility, &item.vis)
                        });
                    let method =
                        MethodItem::new(impl_scope_path.clone(), self_type.clone(), item.clone());
                    items.push(InherentImplItemInfo {
                        visibility,
                        impl_generics: impl_generics.clone(),
                        self_type: self_type.clone(),
                        kind: InherentImplItemKind::Method(method),
                    });
                }
                syn::ImplItem::Type(_)
                | syn::ImplItem::Macro(_)
                | syn::ImplItem::Verbatim(_)
                | _ => {}
            }
        }

        Ok(Self(Arc::new(ImplInner {
            impl_scope_path: Some(impl_scope_path.clone()),
            generics: impl_generics,
            self_type,
            syn_item: Some(item.clone()),
            items,
            resolved: Arc::new(Mutex::new(None)),
        })))
    }

    pub fn resolved(&self, context: &InterpreterContext) -> anyhow::Result<ResolvedImpl> {
        let lock = self.resolved_mut(context)?;
        Ok(lock.clone())
    }

    pub fn resolved_mut(
        &self,
        context: &InterpreterContext,
    ) -> anyhow::Result<MappedMutexGuard<'_, ResolvedImpl>> {
        let mut lock = self.0.resolved.lock();
        if lock.is_some() {
            return Ok(MutexGuard::map(lock, as_mut_unwrap));
        }
        let resolved = ResolvedImpl::parse(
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
        )?;

        *lock = Some(resolved.clone());
        Ok(MutexGuard::map(lock, as_mut_unwrap))
    }

    #[expect(dead_code)]
    pub fn self_type(&self) -> &Type {
        &self.0.self_type
    }

    pub fn items(&self) -> &[InherentImplItemInfo] {
        &self.0.items
    }

    #[expect(dead_code)]
    pub fn has_item(&self, ident: &Ident) -> bool {
        self.0.items.iter().any(|item| item.kind.ident() == ident)
    }

    pub fn item(&self, ident: &Ident) -> Option<InherentImplItem> {
        self.0
            .items
            .iter()
            .find(|item| item.kind.ident() == ident)
            .map(|item| InherentImplItem {
                visibility: item.visibility.clone(),
                self_type: item.self_type.clone(),
                impl_generics: item.impl_generics.clone(),
                kind: item.kind.clone(),
                impl_: self.clone(),
            })
    }

    #[expect(dead_code)]
    pub fn has_method(&self, ident: &Ident) -> bool {
        self.0
            .items
            .iter()
            .any(|m| m.kind.ident() == ident && matches!(m.kind, InherentImplItemKind::Method(_)))
    }

    #[expect(dead_code)]
    pub fn generics(&self) -> &[GenericTypeParameter] {
        &self.0.generics
    }

    #[expect(dead_code)]
    pub fn syn_item(&self) -> Option<&Arc<syn::ItemImpl>> {
        self.0.syn_item.as_ref()
    }
}

fn as_mut_unwrap<T>(value: &mut Option<T>) -> &mut T {
    value.as_mut().unwrap()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ResolvedImplInner {
    type_: Type,
    generics: GenericParams,
    items: Vec<ImplItemDefinition>,
    #[serde(with = "serde_rc")]
    syn_item: Arc<syn::ItemImpl>,
}

/// An impl block with resolved types.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ResolvedImpl(#[serde(with = "serde_rc")] Arc<ResolvedImplInner>);

impl PartialEq for ResolvedImpl {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}
impl Eq for ResolvedImpl {}
impl Hash for ResolvedImpl {
    fn hash<H: Hasher>(&self, state: &mut H) {
        Arc::as_ptr(&self.0).hash(state);
    }
}

impl ResolvedImpl {
    pub fn parse(
        context: &InterpreterContext,
        impl_scope_path: &ScopePath,
        self_type: &Type,
        syn_item: Arc<syn::ItemImpl>,
    ) -> anyhow::Result<Self> {
        let generics = context.scopes.get(impl_scope_path)?.generics.clone();
        let bounds = Bounds::parse(context, impl_scope_path, &syn_item.generics)?;
        let generics = GenericParams::new(generics, bounds);

        let mut inner = ResolvedImplInner {
            type_: self_type.clone(),
            generics: generics.clone(),
            items: Vec::new(),
            syn_item: syn_item.clone(),
        };

        for item in &syn_item.items {
            match item {
                syn::ImplItem::Fn(item) => {
                    match MethodDefinition::parse(
                        context,
                        impl_scope_path,
                        inner.generics.bounds().clone(),
                        self_type,
                        Arc::new(item.clone()),
                    ) {
                        Ok(method) => inner.items.push(ImplItemDefinition::Method(method)),
                        Err(error) => tracing::trace!(?error, "failed to parse impl method"),
                    }
                }
                syn::ImplItem::Const(item) => {
                    match ConstDefinition::parse_impl(
                        context,
                        impl_scope_path,
                        self_type,
                        generics.clone(),
                        item,
                    ) {
                        Ok(const_) => inner.items.push(ImplItemDefinition::Const(const_)),
                        Err(error) => tracing::trace!(?error, "failed to parse impl const"),
                    }
                }
                // Other items are not supported for impls yet
                _ => {}
            }
        }

        Ok(Self(Arc::new(inner)))
    }

    #[expect(dead_code)]
    pub fn type_(&self) -> &Type {
        &self.0.type_
    }

    #[expect(dead_code)]
    pub fn generics(&self) -> &GenericParams {
        &self.0.generics
    }

    #[expect(dead_code)]
    pub fn items(&self) -> &[ImplItemDefinition] {
        &self.0.items
    }

    pub fn item(&self, ident: &Ident) -> anyhow::Result<&ImplItemDefinition> {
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
    ) -> anyhow::Result<ResolvedImpl> {
        if mapping.is_empty() && self.0.generics.params().is_empty() {
            return Ok(self.clone());
        }

        let generics = self.0.generics.substitute_params(mapping, context, span)?;

        let mut items = Vec::new();
        for item in &self.0.items {
            match item {
                ImplItemDefinition::Method(method) => {
                    items.push(ImplItemDefinition::Method(
                        method.instantiate_impl(mapping, context, span)?,
                    ));
                }
                ImplItemDefinition::Const(const_) => {
                    // TODO: do consts need instantiation?
                    items.push(ImplItemDefinition::Const(const_.clone()));
                }
            }
        }

        let inner = ResolvedImplInner {
            type_: self.0.type_.substitute_params(mapping),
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
            .with_context(|| format!("no method {:?} in impl {}", name, this.type_))?
            .as_method_mut()
            .with_context(|| format!("{:?} is not a method in impl {}", name, this.type_))
    }

    pub fn syn_item(&self) -> &Arc<syn::ItemImpl> {
        &self.0.syn_item
    }
}
