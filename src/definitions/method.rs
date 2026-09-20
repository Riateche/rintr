use {
    super::ImplOrTraitInfo,
    crate::{
        ScopePath,
        definitions::{
            FunctionDefinition, SubstitutionContext, TraitDefinition, function::FunctionItemKind,
        },
        error::{ErrorLevel, Result},
        packages::Definitions,
        scope_path::ScopePathComponent,
        type_::Type,
    },
    derive_more::From,
    serde::{Deserialize, Serialize},
    std::{
        hash::{Hash, Hasher},
        sync::Arc,
    },
    syn::Ident,
};

#[derive(derive_more::Debug, Clone, Serialize, Deserialize)]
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

#[derive(derive_more::Debug, From)]
pub enum TraitFnItem {
    /// Method or associated function in an inherent impl or a trait impl.
    Impl(#[debug(skip)] Arc<syn::ImplItemFn>),
    /// Default implementation of a trait method provided within the trait body.
    Default(#[debug(skip)] Arc<syn::TraitItemFn>),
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
        context: Definitions<'_>,
        impl_or_trait_scope_path: &ScopePath,
        impl_or_trait_info: &ImplOrTraitInfo,
        item: impl Into<TraitFnItem>,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        let item = item.into();
        let has_receiver_argument =
            matches!(item.sig().inputs.first(), Some(syn::FnArg::Receiver(_)));
        let fn_scope_path =
            impl_or_trait_scope_path.join(ScopePathComponent::Function(item.sig().ident.clone()));
        let function = FunctionDefinition::parse(
            context,
            &fn_scope_path,
            Some(impl_or_trait_info),
            &match item {
                TraitFnItem::Impl(item) => FunctionItemKind::Associated(item),
                TraitFnItem::Default(item) => FunctionItemKind::TraitDefault(item),
            },
            error_level,
        )?;
        Ok(Self(Arc::new(MethodDefinitionInner {
            function,
            self_type: impl_or_trait_info.self_type.clone(),
            trait_: None,
            has_receiver_argument,
        })))
    }

    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<MethodDefinition> {
        let inner = MethodDefinitionInner {
            function: self.0.function.substitute_params(context)?,
            self_type: self.0.self_type.substitute_params(context)?,
            trait_: self.0.trait_.clone(),
            has_receiver_argument: self.0.has_receiver_argument,
        };
        Ok(MethodDefinition(Arc::new(inner)))
    }

    pub fn substitute_params_only(
        &self,
        context: SubstitutionContext<'_>,
    ) -> Result<MethodDefinition> {
        let inner = MethodDefinitionInner {
            function: self.0.function.substitute_params_only(context)?,
            self_type: self.0.self_type.substitute_params(context)?,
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
}
