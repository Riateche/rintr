use {
    crate::{
        ScopePath,
        context::InterpreterContext,
        definitions::{
            FunctionDefinition, GenericTypeParameter, TraitDefinition, function::FunctionItemKind,
        },
        scope_path::ScopePathComponent,
        type_::{FnType, Type},
        value::{FnValue, ValueBox},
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
    /// Function representation of this method.
    function: FunctionDefinition,
    /// Type this method belongs to (type of `Self`).
    self_type: Type,
    /// Trait, if this is a trait impl method.
    trait_: Option<TraitDefinition>,
    /// Whether this method has a `self` argument.
    has_receiver_argument: bool,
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
        let fn_scope_path =
            impl_scope_path.join(ScopePathComponent::Function(item.sig.ident.clone()));
        let function = FunctionDefinition::parse(
            context,
            &fn_scope_path,
            &FunctionItemKind::Associated(item.clone()),
        )?;
        Ok(Self(Arc::new(MethodDefinitionInner {
            function,
            self_type: self_type.clone(),
            trait_: None,
            has_receiver_argument: matches!(item.sig.inputs.first(), Some(syn::FnArg::Receiver(_))),
        })))
    }

    pub fn as_function(&self) -> &FunctionDefinition {
        &self.0.function
    }

    pub fn as_function_mut(&mut self) -> &mut FunctionDefinition {
        &mut Arc::make_mut(&mut self.0).function
    }

    #[expect(dead_code)]
    pub fn fn_scope_path(&self) -> &ScopePath {
        self.0.function.fn_scope_path()
    }

    pub fn generics(&self) -> &[GenericTypeParameter] {
        self.0.function.generics()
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
        self.0.function.ident()
    }

    #[expect(dead_code)]
    pub fn fn_type(&self) -> &FnType {
        self.0.function.fn_type()
    }

    pub fn arguments(&self) -> &[Type] {
        self.0.function.fn_type().arguments()
    }

    pub fn return_type(&self) -> &Type {
        self.0.function.fn_type().return_type()
    }

    pub fn receiver_type(&self) -> Option<&Type> {
        if self.0.has_receiver_argument {
            Some(&self.arguments()[0])
        } else {
            None
        }
    }

    pub fn arguments_excluding_receiver(&self) -> &[Type] {
        if self.0.has_receiver_argument {
            &self.arguments()[1..]
        } else {
            self.arguments()
        }
    }

    pub fn instantiate(&self, generics: Vec<Type>) -> anyhow::Result<MethodDefinition> {
        ensure!(
            generics.len() == self.0.function.generics().len(),
            "invalid number of generic parameters"
        );
        let mapping: IndexMap<GenericTypeParameter, Type> = self
            .0
            .function
            .generics()
            .iter()
            .cloned()
            .zip(generics.clone())
            .collect();

        Ok(Self(Arc::new(MethodDefinitionInner {
            function: self.0.function.instantiate(generics)?,
            self_type: self.0.self_type.substitute_params(&mapping),
            // TODO: substitute?
            trait_: self.0.trait_.clone(),
            has_receiver_argument: self.0.has_receiver_argument,
        })))
    }

    pub fn as_value(&self) -> ValueBox {
        ValueBox::new(FnValue(self.as_function().clone()))
    }
}
