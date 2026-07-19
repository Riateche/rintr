use {
    crate::{
        ScopePath,
        context::InterpreterContext,
        definitions::{
            FunctionDefinition, TraitDefinition, TypeParameter, TypeParameterDeclaration,
            bounds::Bounds, function::FunctionItemKind,
        },
        scope_path::ScopePathComponent,
        type_::Type,
        value::{FnValue, ValueBox},
    },
    derivative::Derivative,
    derive_more::From,
    indexmap::IndexMap,
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
    std::{
        hash::{Hash, Hasher},
        sync::Arc,
    },
    syn::Ident,
};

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

#[derive(Debug, From)]
pub enum TraitFnItem {
    /// Method or associated function in an inherent impl or a trait impl.
    Impl(Arc<syn::ImplItemFn>),
    /// Default implementation of a trait method provided within the trait body.
    Default(Arc<syn::TraitItemFn>),
}

impl TraitFnItem {
    pub fn sig(&self) -> &syn::Signature {
        match self {
            TraitFnItem::Impl(item) => &item.sig,
            TraitFnItem::Default(item) => &item.sig,
        }
    }
}

impl MethodDefinition {
    pub fn parse(
        context: &InterpreterContext,
        impl_or_trait_scope_path: &ScopePath,
        impl_or_trait_bounds: Bounds,
        self_type: &Type,
        item: impl Into<TraitFnItem>,
    ) -> anyhow::Result<Self> {
        let item = item.into();
        let impl_or_trait_generics = context
            .scopes
            .get(impl_or_trait_scope_path)?
            .type_params
            .clone();
        let has_receiver_argument =
            matches!(item.sig().inputs.first(), Some(syn::FnArg::Receiver(_)));
        let fn_scope_path =
            impl_or_trait_scope_path.join(ScopePathComponent::Function(item.sig().ident.clone()));
        let function = FunctionDefinition::parse(
            context,
            &fn_scope_path,
            &match item {
                TraitFnItem::Impl(item) => FunctionItemKind::Associated {
                    item,
                    impl_params: TypeParameterDeclaration::new(
                        impl_or_trait_generics,
                        impl_or_trait_bounds,
                    ),
                },
                TraitFnItem::Default(item) => FunctionItemKind::TraitDefault {
                    item,
                    trait_params: TypeParameterDeclaration::new(
                        impl_or_trait_generics,
                        impl_or_trait_bounds,
                    ),
                },
            },
        )?;
        Ok(Self(Arc::new(MethodDefinitionInner {
            function,
            self_type: self_type.clone(),
            trait_: None,
            has_receiver_argument,
        })))
    }

    pub fn instantiate_impl(
        &self,
        mapping: &IndexMap<TypeParameter, Type>,
        context: &InterpreterContext,
        span: &Span,
    ) -> anyhow::Result<MethodDefinition> {
        let inner = MethodDefinitionInner {
            function: self.0.function.instantiate_impl(mapping, context, span)?,
            self_type: self.0.self_type.substitute_params(mapping),
            trait_: self.0.trait_.clone(),
            has_receiver_argument: self.0.has_receiver_argument,
        };
        Ok(MethodDefinition(Arc::new(inner)))
    }

    #[expect(dead_code)]
    pub fn instantiate(
        &self,
        mapping: &IndexMap<TypeParameter, Type>,
        context: &InterpreterContext,
        span: &Span,
    ) -> anyhow::Result<MethodDefinition> {
        let inner = MethodDefinitionInner {
            function: self.0.function.instantiate(mapping, context, span)?,
            self_type: self.0.self_type.substitute_params(mapping),
            trait_: self.0.trait_.clone(),
            has_receiver_argument: self.0.has_receiver_argument,
        };
        Ok(MethodDefinition(Arc::new(inner)))
    }

    pub fn as_function(&self) -> &FunctionDefinition {
        &self.0.function
    }

    pub fn as_function_mut(&mut self) -> &mut FunctionDefinition {
        &mut Arc::make_mut(&mut self.0).function
    }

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

    pub fn arguments(&self) -> &[Type] {
        self.0.function.fn_type().arguments()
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

    pub fn as_value(&self) -> ValueBox {
        ValueBox::new(FnValue(self.as_function().clone()))
    }
}
