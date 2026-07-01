use {
    crate::{
        ScopePath,
        context::InterpreterContext,
        error::unsupported,
        executor::{syn_return_type_to_type, syn_type_to_type},
        trait_::TraitDefinition,
        type_::Type,
        value::ValueBox,
    },
    anyhow::Context,
    derivative::Derivative,
    parking_lot::Mutex,
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
    std::{borrow::Cow, sync::Arc},
    syn::Ident,
};

#[derive(Debug, Serialize, Deserialize)]
struct MethodItemInner {
    impl_scope_path: Option<ScopePath>,
    self_type: Type,
    item: Option<syn::ImplItemFn>,
    name: Ident,
    #[serde(with = "serde_rc")]
    resolved: Arc<Mutex<Option<Method>>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MethodItem(#[serde(with = "serde_rc")] Arc<MethodItemInner>);

impl MethodItem {
    pub fn new(impl_scope_path: ScopePath, self_type: Type, item: syn::ImplItemFn) -> Self {
        Self(Arc::new(MethodItemInner {
            impl_scope_path: Some(impl_scope_path),
            self_type,
            name: item.sig.ident.clone(),
            item: Some(item),
            resolved: Arc::new(Mutex::new(None)),
        }))
    }

    pub fn resolved(&self, context: &InterpreterContext) -> anyhow::Result<Method> {
        let mut lock = self.0.resolved.lock();
        if let Some(value) = &*lock {
            return Ok(value.clone());
        }
        let resolved = Method::parse(
            context,
            self.0
                .impl_scope_path
                .as_ref()
                .context("cannot resolve built-in method")?,
            &self.0.self_type,
            self.0
                .item
                .as_ref()
                .context("cannot resolve built-in method")?,
        )?;

        *lock = Some(resolved.clone());
        Ok(resolved)
    }

    pub fn self_type(&self) -> &Type {
        &self.0.self_type
    }

    pub fn name(&self) -> &Ident {
        &self.0.name
    }
}
impl PartialEq for MethodItem {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}
impl Eq for MethodItem {}
impl std::hash::Hash for MethodItem {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        Arc::as_ptr(&self.0).hash(state);
    }
}

#[derive(Derivative, Clone, Serialize, Deserialize)]
#[derivative(Debug)]
pub struct Method {
    /// Type this method belongs to (type of `Self`).
    pub self_type: Type,
    /// Trait, if this is a trait impl method.
    pub trait_: Option<TraitDefinition>,

    /// Whether this method has a `self` argument.
    pub has_receiver_argument: bool,
    pub name: Ident,
    /// Including receiver argument.
    pub arguments: Vec<Type>,
    pub return_type: Type,
    pub kind: MethodKind,
    /// Native implementation of the method.
    /// `builtin` takes precedence over `kind`.
    #[serde(skip)]
    #[derivative(Debug = "ignore")]
    pub builtin: Option<BuiltinFn>,
    // TODO: check return type
}

impl Method {
    pub fn parse(
        context: &InterpreterContext,
        scope_path: &ScopePath,
        self_type: &Type,
        item: &syn::ImplItemFn,
    ) -> anyhow::Result<Self> {
        let first_arg = item.sig.inputs.first();
        let Some(syn::FnArg::Receiver(receiver)) = first_arg else {
            return Err(unsupported(item, "method without receiver").into());
        };

        if receiver.colon_token.is_some() {
            return Err(unsupported(receiver, "only bare `self` receiver is supported").into());
        }
        let item_fn = syn::ItemFn {
            attrs: item.attrs.clone(),
            vis: item.vis.clone(),
            sig: item.sig.clone(),
            block: Box::new(item.block.clone()),
        };
        let arguments_with_receiver = item
            .sig
            .inputs
            .iter()
            .map(|arg| match arg {
                // TODO: replace with actual receiver type
                syn::FnArg::Receiver(_) => Ok(self_type.clone()),
                syn::FnArg::Typed(pt) => syn_type_to_type(context, scope_path, &pt.ty),
            })
            .collect::<anyhow::Result<Vec<_>>>()?;
        let return_type = syn_return_type_to_type(context, scope_path, &item.sig.output)?;
        Ok(Method {
            self_type: self_type.clone(),
            trait_: None,
            has_receiver_argument: true,
            name: item.sig.ident.clone(),
            arguments: arguments_with_receiver,
            return_type,
            kind: MethodKind::Normal(Arc::new(item_fn)),
            builtin: None,
        })
    }

    pub fn receiver_type(&self) -> Option<&Type> {
        if self.has_receiver_argument {
            Some(&self.arguments[0])
        } else {
            None
        }
    }

    pub fn arguments_excluding_receiver(&self) -> &[Type] {
        if self.has_receiver_argument {
            &self.arguments[1..]
        } else {
            &self.arguments
        }
    }
}

pub type BuiltinFn =
    Arc<dyn Fn(&[(Cow<'_, Span>, ValueBox)]) -> anyhow::Result<ValueBox> + Send + Sync>;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum MethodKind {
    Normal(#[serde(with = "serde_rc")] Arc<syn::ItemFn>),
}
