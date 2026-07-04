use {
    crate::{
        ScopePath,
        builtins::BuiltinFn,
        context::InterpreterContext,
        definitions::{GenericTypeParameter, TraitDefinition},
        executor::{parse_generics, syn_return_type_to_type, syn_type_to_type},
        scope_path::ScopePathComponent,
        type_::Type,
    },
    anyhow::{Context, ensure},
    derivative::Derivative,
    indexmap::IndexMap,
    parking_lot::Mutex,
    serde::{Deserialize, Serialize},
    std::sync::Arc,
    syn::Ident,
};

#[derive(Debug, Serialize, Deserialize)]
struct MethodItemInner {
    impl_scope_path: Option<ScopePath>,
    self_type: Type,
    item: Option<syn::ImplItemFn>,
    name: Ident,
    #[serde(with = "serde_rc")]
    resolved: Arc<Mutex<Option<MethodDefinition>>>,
}

/// Method item (a `fn` inside an `impl`).
///
/// `MethodItem` is created and registered during impl registration phase
/// to facilitate method resolution.
/// It can be used later at execution stage to obtain an `MethodDefinition`.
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

    pub fn resolved(&self, context: &InterpreterContext) -> anyhow::Result<MethodDefinition> {
        let mut lock = self.0.resolved.lock();
        if let Some(value) = &*lock {
            return Ok(value.clone());
        }
        let resolved = MethodDefinition::parse(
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
pub struct MethodDefinition {
    pub method_scope_path: ScopePath,
    pub generics: Vec<GenericTypeParameter>,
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
    #[serde(with = "serde_rc")]
    pub item: Arc<syn::ItemFn>,
    /// Native implementation of the method.
    /// `builtin` takes precedence over `kind`.
    #[serde(skip)]
    #[derivative(Debug = "ignore")]
    pub builtin: Option<BuiltinFn>,
    // TODO: check return type
}

impl MethodDefinition {
    pub fn parse(
        context: &InterpreterContext,
        impl_scope_path: &ScopePath,
        self_type: &Type,
        item: &syn::ImplItemFn,
    ) -> anyhow::Result<Self> {
        let item_fn = syn::ItemFn {
            attrs: item.attrs.clone(),
            vis: item.vis.clone(),
            sig: item.sig.clone(),
            block: Box::new(item.block.clone()),
        };
        let method_scope_path =
            impl_scope_path.join(ScopePathComponent::Function(item.sig.ident.clone()));
        let arguments_with_receiver = item
            .sig
            .inputs
            .iter()
            .map(|arg| match arg {
                syn::FnArg::Receiver(receiver) => {
                    syn_type_to_type(context, &method_scope_path, &receiver.ty)
                }
                syn::FnArg::Typed(pat_type) => {
                    syn_type_to_type(context, &method_scope_path, &pat_type.ty)
                }
            })
            .collect::<anyhow::Result<Vec<_>>>()?;
        let return_type = syn_return_type_to_type(context, &method_scope_path, &item.sig.output)?;
        Ok(MethodDefinition {
            generics: parse_generics(context, &method_scope_path, &item.sig.generics)?,
            method_scope_path,
            self_type: self_type.clone(),
            trait_: None,
            has_receiver_argument: matches!(item.sig.inputs.first(), Some(syn::FnArg::Receiver(_))),
            name: item.sig.ident.clone(),
            arguments: arguments_with_receiver,
            return_type,
            item: Arc::new(item_fn),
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

    pub fn instantiate(&self, generics: Vec<Type>) -> anyhow::Result<MethodDefinition> {
        ensure!(
            generics.len() == self.generics.len(),
            "invalid number of generic parameters"
        );
        let mapping: IndexMap<GenericTypeParameter, Type> =
            self.generics.iter().cloned().zip(generics).collect();

        Ok(MethodDefinition {
            method_scope_path: self.method_scope_path.clone(),
            generics: Vec::new(),
            self_type: self.self_type.substitute_params(&mapping),
            // TODO: substitute?
            trait_: self.trait_.clone(),
            has_receiver_argument: self.has_receiver_argument,
            name: self.name.clone(),
            arguments: self
                .arguments
                .iter()
                .map(|t| t.substitute_params(&mapping))
                .collect(),
            return_type: self.return_type.substitute_params(&mapping),
            item: self.item.clone(),
            builtin: self.builtin.clone(),
        })
    }
}
