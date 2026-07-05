use {
    crate::{
        ScopePath,
        builtins::BuiltinFn,
        context::InterpreterContext,
        definitions::{GenericTypeParameter, TraitDefinition},
        executor::{syn_return_type_to_type, syn_type_to_type},
        scope_path::ScopePathComponent,
        type_::{FnType, Type},
        value::{MethodValue, ValueBox},
    },
    anyhow::{Context, ensure},
    derivative::Derivative,
    indexmap::IndexMap,
    parking_lot::Mutex,
    serde::{Deserialize, Serialize},
    std::{
        hash::{Hash, Hasher},
        sync::Arc,
    },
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

    #[expect(dead_code)]
    pub fn self_type(&self) -> &Type {
        &self.0.self_type
    }

    pub fn ident(&self) -> &Ident {
        &self.0.name
    }
}
impl PartialEq for MethodItem {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}
impl Eq for MethodItem {}
impl Hash for MethodItem {
    fn hash<H: Hasher>(&self, state: &mut H) {
        Arc::as_ptr(&self.0).hash(state);
    }
}

#[derive(Derivative, Clone, Serialize, Deserialize)]
#[derivative(Debug)]
struct MethodDefinitionInner {
    method_scope_path: ScopePath,
    generics: Vec<GenericTypeParameter>,
    /// Type this method belongs to (type of `Self`).
    self_type: Type,
    /// Trait, if this is a trait impl method.
    trait_: Option<TraitDefinition>,

    /// Whether this method has a `self` argument.
    has_receiver_argument: bool,
    ident: Ident,
    /// Including receiver argument.
    fn_type: FnType,
    #[serde(with = "serde_rc")]
    item: Arc<syn::ItemFn>,
    /// Native implementation of the method.
    /// `builtin` takes precedence over `kind`.
    #[serde(skip)]
    #[derivative(Debug = "ignore")]
    builtin: Option<BuiltinFn>,
    // TODO: check return type
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MethodDefinition(#[serde(with = "serde_rc")] Arc<MethodDefinitionInner>);

impl PartialEq for MethodDefinition {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}
impl Eq for MethodDefinition {}
impl Hash for MethodDefinition {
    fn hash<H: Hasher>(&self, state: &mut H) {
        Arc::as_ptr(&self.0).hash(state);
    }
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
        let generics = context.scopes.get(&method_scope_path)?.generics.clone();
        Ok(Self(Arc::new(MethodDefinitionInner {
            generics,
            method_scope_path,
            self_type: self_type.clone(),
            trait_: None,
            has_receiver_argument: matches!(item.sig.inputs.first(), Some(syn::FnArg::Receiver(_))),
            ident: item.sig.ident.clone(),
            fn_type: FnType::new(arguments_with_receiver, return_type),
            item: Arc::new(item_fn),
            builtin: None,
        })))
    }

    pub fn method_scope_path(&self) -> &ScopePath {
        &self.0.method_scope_path
    }

    pub fn generics(&self) -> &[GenericTypeParameter] {
        &self.0.generics
    }

    #[expect(dead_code)]
    pub fn self_type(&self) -> &Type {
        &self.0.self_type
    }

    #[expect(dead_code)]
    pub fn trait_(&self) -> Option<&TraitDefinition> {
        self.0.trait_.as_ref()
    }

    pub fn has_receiver_argument(&self) -> bool {
        self.0.has_receiver_argument
    }

    pub fn ident(&self) -> &Ident {
        &self.0.ident
    }

    pub fn fn_type(&self) -> &FnType {
        &self.0.fn_type
    }

    pub fn arguments(&self) -> &[Type] {
        self.0.fn_type.arguments()
    }

    pub fn return_type(&self) -> &Type {
        self.0.fn_type.return_type()
    }

    pub fn item(&self) -> &Arc<syn::ItemFn> {
        &self.0.item
    }

    pub fn builtin(&self) -> Option<&BuiltinFn> {
        self.0.builtin.as_ref()
    }

    pub fn set_builtin(&mut self, builtin: Option<BuiltinFn>) {
        Arc::make_mut(&mut self.0).builtin = builtin;
    }

    pub fn receiver_type(&self) -> Option<&Type> {
        if self.0.has_receiver_argument {
            Some(&self.0.fn_type.arguments()[0])
        } else {
            None
        }
    }

    pub fn arguments_excluding_receiver(&self) -> &[Type] {
        if self.0.has_receiver_argument {
            &self.0.fn_type.arguments()[1..]
        } else {
            self.0.fn_type.arguments()
        }
    }

    pub fn instantiate(&self, generics: Vec<Type>) -> anyhow::Result<MethodDefinition> {
        ensure!(
            generics.len() == self.0.generics.len(),
            "invalid number of generic parameters"
        );
        let mapping: IndexMap<GenericTypeParameter, Type> =
            self.0.generics.iter().cloned().zip(generics).collect();

        Ok(Self(Arc::new(MethodDefinitionInner {
            method_scope_path: self.0.method_scope_path.clone(),
            generics: Vec::new(),
            self_type: self.0.self_type.substitute_params(&mapping),
            // TODO: substitute?
            trait_: self.0.trait_.clone(),
            has_receiver_argument: self.0.has_receiver_argument,
            ident: self.0.ident.clone(),
            fn_type: self.0.fn_type.substitute_params(&mapping),
            item: self.0.item.clone(),
            builtin: self.0.builtin.clone(),
        })))
    }

    pub fn as_value(&self) -> ValueBox {
        ValueBox::new(MethodValue(self.clone()))
    }
}
