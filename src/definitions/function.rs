//! Functions.

use {
    crate::{
        Error, ErrorId,
        builtins::BuiltinFn,
        context::InterpreterContext,
        definitions::{
            EnumVariantDefinition, FieldsDefinitionKind, GenericTypeParameter, StructDefinition,
            bounds::Bounds, generic_param::GenericParams,
        },
        executor::{syn_return_type_to_type, syn_type_to_type},
        name_resolver::PathContext,
        parser::ItemFnNoBody,
        type_::Type,
        value::FnValue,
    },
    anyhow::{Context, bail},
    derivative::Derivative,
    derive_more::From,
    indexmap::IndexMap,
    parking_lot::Mutex,
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
    std::{
        borrow::Cow,
        hash::{Hash, Hasher},
        sync::Arc,
    },
    syn::{Ident, spanned::Spanned},
};

use crate::{scope_path::ScopePath, type_::FnType, value::ValueBox};

#[derive(Debug, Clone, PartialEq, From, Serialize, Deserialize)]
pub enum FunctionItemKind {
    Regular(syn::ItemFn),
    Associated {
        #[serde(with = "serde_rc")]
        item: Arc<syn::ImplItemFn>,
        impl_generics: Vec<GenericTypeParameter>,
        impl_bounds: Bounds,
    },
    TraitDefault {
        #[serde(with = "serde_rc")]
        item: Arc<syn::TraitItemFn>,
        trait_generics: Vec<GenericTypeParameter>,
        trait_bounds: Bounds,
    },
    NoBody(ItemFnNoBody),
}

impl FunctionItemKind {
    pub fn sig(&self) -> &syn::Signature {
        match self {
            FunctionItemKind::Regular(item) => &item.sig,
            FunctionItemKind::Associated { item, .. } => &item.sig,
            FunctionItemKind::NoBody(item) => &item.sig,
            FunctionItemKind::TraitDefault { item, .. } => &item.sig,
        }
    }

    pub fn attrs(&self) -> &[syn::Attribute] {
        match self {
            FunctionItemKind::Regular(item) => &item.attrs,
            FunctionItemKind::Associated { item, .. } => &item.attrs,
            FunctionItemKind::NoBody(item) => &item.attrs,
            FunctionItemKind::TraitDefault { item, .. } => &item.attrs,
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct FunctionItemInner {
    fn_scope_path: ScopePath,
    item: FunctionItemKind,
    generics: Vec<GenericTypeParameter>,
    #[serde(with = "serde_rc")]
    definition: Arc<Mutex<Option<FunctionDefinition>>>,
}

/// Type namespace item corresponding to a function (that is not a part of an `impl`).
///
/// `FunctionItem` is created and registered during scope initialization phase.
/// It can be used later at execution stage to obtain a `FunctionDefinition`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FunctionItem(#[serde(with = "serde_rc")] Arc<FunctionItemInner>);

impl PartialEq for FunctionItem {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl FunctionItem {
    pub fn new(
        fn_scope_path: ScopePath,
        generics: Vec<GenericTypeParameter>,
        item: impl Into<FunctionItemKind>,
    ) -> Self {
        Self(Arc::new(FunctionItemInner {
            fn_scope_path,
            generics,
            item: item.into(),
            definition: Arc::new(Mutex::new(None)),
        }))
    }

    pub fn ident(&self) -> &Ident {
        &self.0.item.sig().ident
    }

    pub fn fn_scope_path(&self) -> &ScopePath {
        &self.0.fn_scope_path
    }

    pub fn definition(&self, context: &InterpreterContext) -> anyhow::Result<FunctionDefinition> {
        let mut lock = self.0.definition.lock();
        if let Some(value) = &*lock {
            return Ok(value.clone());
        }
        let definition = FunctionDefinition::parse(context, &self.0.fn_scope_path, &self.0.item)?;
        *lock = Some(definition.clone());
        Ok(definition)
    }
}

#[derive(Derivative, Clone, Serialize, Deserialize)]
#[derivative(Debug)]
struct FunctionDefinitionInner {
    ident: Ident,
    generics: Vec<GenericTypeParameter>,
    bounds: Bounds,
    is_test: bool,
    implementation: FunctionImplementation,
    fn_type: FnType,
    /// Definition scope. Used as a parent scope for the block when executing the function.
    fn_scope_path: ScopePath,
    /// Native implementation of the method.
    /// `builtin` takes precedence over `implementation`.
    #[serde(skip)]
    #[derivative(Debug = "ignore")]
    builtin: Option<BuiltinFn>,
}

/// Function (not inside an `impl`) with resolved types.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FunctionDefinition(#[serde(with = "serde_rc")] Arc<FunctionDefinitionInner>);

impl PartialEq for FunctionDefinition {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}
impl Eq for FunctionDefinition {}
impl Hash for FunctionDefinition {
    fn hash<H: Hasher>(&self, state: &mut H) {
        Arc::as_ptr(&self.0).hash(state);
    }
}

impl FunctionDefinition {
    pub fn parse(
        context: &InterpreterContext,
        fn_scope_path: &ScopePath,
        item: &FunctionItemKind,
    ) -> anyhow::Result<Self> {
        let arguments = item
            .sig()
            .inputs
            .iter()
            .map(|arg| match arg {
                syn::FnArg::Typed(pat_type) => syn_type_to_type(
                    context,
                    fn_scope_path,
                    &pat_type.ty,
                    PathContext::Declaration,
                ),
                syn::FnArg::Receiver(receiver) => syn_type_to_type(
                    context,
                    fn_scope_path,
                    &receiver.ty,
                    PathContext::Declaration,
                ),
            })
            .collect::<anyhow::Result<Vec<_>>>()?;
        let return_type = syn_return_type_to_type(context, fn_scope_path, &item.sig().output)?;
        let generics = context.scopes.get(fn_scope_path)?.generics.clone();
        Ok(FunctionDefinition::new(
            item.sig().ident.clone(),
            generics,
            Bounds::parse(context, fn_scope_path, &item.sig().generics)?,
            item.attrs().iter().any(|a| a.path().is_ident("test")),
            match item {
                FunctionItemKind::Regular(item) => {
                    FunctionImplementation::Regular(Arc::new(item.clone()))
                }
                FunctionItemKind::TraitDefault {
                    item,
                    trait_generics,
                    trait_bounds,
                } => FunctionImplementation::TraitDefault {
                    item: item.clone(),
                    trait_generics: GenericParams::new(trait_generics.clone()),
                    trait_bounds: trait_bounds.clone(),
                },
                FunctionItemKind::Associated {
                    item,
                    impl_generics,
                    impl_bounds,
                } => FunctionImplementation::Associated {
                    item: item.clone(),
                    impl_generics: GenericParams::new(impl_generics.clone()),
                    impl_bounds: impl_bounds.clone(),
                },
                FunctionItemKind::NoBody(item) => {
                    bail!(Error::new(
                        ErrorId::Unsupported,
                        &item.sig,
                        format!("unsupported function: {}", fn_scope_path),
                        "cannot call function without body",
                    ));
                }
            },
            FnType::new(arguments, return_type),
            fn_scope_path.clone(),
        ))
    }

    pub fn new(
        ident: Ident,
        generics: Vec<GenericTypeParameter>,
        bounds: Bounds,
        is_test: bool,
        implementation: FunctionImplementation,
        fn_type: FnType,
        fn_scope_path: ScopePath,
    ) -> Self {
        Self(Arc::new(FunctionDefinitionInner {
            ident,
            generics,
            bounds,
            is_test,
            implementation,
            fn_type,
            fn_scope_path,
            builtin: None,
        }))
    }

    pub fn ident(&self) -> &Ident {
        &self.0.ident
    }

    pub fn is_test(&self) -> bool {
        self.0.is_test
    }

    pub fn implementation(&self) -> &FunctionImplementation {
        &self.0.implementation
    }

    pub fn fn_type(&self) -> &FnType {
        &self.0.fn_type
    }

    pub fn fn_scope_path(&self) -> &ScopePath {
        &self.0.fn_scope_path
    }

    pub fn as_value(&self) -> ValueBox {
        ValueBox::new(FnValue(self.clone()))
    }

    pub fn generics(&self) -> &[GenericTypeParameter] {
        &self.0.generics
    }

    pub fn impl_or_trait_generics(&self) -> Option<&GenericParams> {
        match &self.0.implementation {
            FunctionImplementation::Associated { impl_generics, .. } => Some(impl_generics),
            FunctionImplementation::TraitDefault { trait_generics, .. } => Some(trait_generics),
            FunctionImplementation::Regular(_)
            | FunctionImplementation::VariantConstructor { .. }
            | FunctionImplementation::StructConstructor { .. } => None,
        }
    }

    pub fn impl_or_trait_bounds(&self) -> Option<&Bounds> {
        match &self.0.implementation {
            FunctionImplementation::Associated { impl_bounds, .. } => Some(impl_bounds),
            FunctionImplementation::TraitDefault { trait_bounds, .. } => Some(trait_bounds),
            FunctionImplementation::Regular(_)
            | FunctionImplementation::VariantConstructor { .. }
            | FunctionImplementation::StructConstructor { .. } => None,
        }
    }

    pub fn builtin(&self) -> Option<&BuiltinFn> {
        self.0.builtin.as_ref()
    }

    pub fn set_builtin(&mut self, builtin: Option<BuiltinFn>) {
        Arc::make_mut(&mut self.0).builtin = builtin;
    }

    pub fn instantiate_impl(
        &self,
        mapping: &IndexMap<GenericTypeParameter, Type>,
        context: &InterpreterContext,
        span: &Span,
    ) -> anyhow::Result<FunctionDefinition> {
        let Some(impl_generics) = self.impl_or_trait_generics() else {
            return Ok(self.clone());
        };
        if mapping.is_empty() && impl_generics.is_set() {
            return Ok(self.clone());
        }
        if let Some(bounds) = self.impl_or_trait_bounds() {
            bounds.validate(mapping, context, span)?;
        }

        let mut impl_param_values = Vec::new();
        if impl_generics.is_set() {
            for (param, old_value) in impl_generics.params.iter().zip(&impl_generics.values) {
                if let Some(type_) = mapping.get(param) {
                    impl_param_values.push(type_.clone());
                } else {
                    impl_param_values.push(old_value.clone());
                }
            }
        } else {
            for param in &impl_generics.params {
                if let Some(type_) = mapping.get(param) {
                    impl_param_values.push(type_.clone());
                } else {
                    bail!(
                        "cannot instantiate impl: parameter `{}` is unset",
                        param.ident()
                    );
                }
            }
        }

        let inner = FunctionDefinitionInner {
            ident: self.0.ident.clone(),
            generics: self.0.generics.clone(),
            bounds: self.0.bounds.clone(),
            is_test: self.is_test(),
            implementation: match &self.0.implementation {
                FunctionImplementation::TraitDefault { item, .. } => {
                    FunctionImplementation::TraitDefault {
                        item: item.clone(),
                        trait_generics: GenericParams {
                            params: impl_generics.params.clone(),
                            values: impl_param_values,
                        },
                        trait_bounds: Bounds::empty(),
                    }
                }
                FunctionImplementation::Associated { item, .. } => {
                    FunctionImplementation::Associated {
                        item: item.clone(),
                        impl_generics: GenericParams {
                            params: impl_generics.params.clone(),
                            values: impl_param_values,
                        },
                        impl_bounds: Bounds::empty(),
                    }
                }
                FunctionImplementation::Regular(_)
                | FunctionImplementation::VariantConstructor { .. }
                | FunctionImplementation::StructConstructor { .. } => self.0.implementation.clone(),
            },
            fn_type: self.0.fn_type.substitute_params(mapping),
            fn_scope_path: self.0.fn_scope_path.clone(),
            builtin: self.0.builtin.clone(),
        };

        Ok(Self(Arc::new(inner)))
    }

    pub fn instantiate(
        &self,
        mapping: &IndexMap<GenericTypeParameter, Type>,
        context: &InterpreterContext,
        span: &Span,
    ) -> anyhow::Result<FunctionDefinition> {
        if mapping.is_empty() && self.0.generics.is_empty() {
            return Ok(self.clone());
        }
        self.0.bounds.validate(mapping, context, span)?;
        let own_generics = self
            .0
            .generics
            .iter()
            .map(|param| {
                mapping
                    .get(param)
                    .with_context(|| {
                        format!(
                            "cannot instantiate function: parameter `{}` is unset",
                            param.ident()
                        )
                    })
                    .cloned()
            })
            .collect::<anyhow::Result<Vec<_>>>()?;
        let inner = FunctionDefinitionInner {
            ident: self.0.ident.clone(),
            generics: Vec::new(),
            bounds: Bounds::empty(),
            is_test: self.is_test(),
            implementation: match &self.0.implementation {
                FunctionImplementation::Regular(_)
                | FunctionImplementation::TraitDefault { .. }
                | FunctionImplementation::Associated { .. } => self.0.implementation.clone(),
                FunctionImplementation::VariantConstructor { variant, .. } => {
                    FunctionImplementation::VariantConstructor {
                        variant: variant.clone(),
                        generics: own_generics,
                    }
                }
                FunctionImplementation::StructConstructor { struct_, .. } => {
                    FunctionImplementation::StructConstructor {
                        struct_: struct_.clone(),
                        generics: own_generics,
                    }
                }
            },
            fn_type: self.0.fn_type.substitute_params(mapping),
            fn_scope_path: self.0.fn_scope_path.clone(),
            builtin: self.0.builtin.clone(),
        };

        Ok(Self(Arc::new(inner)))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum FunctionImplementation {
    Regular(#[serde(with = "serde_rc")] Arc<syn::ItemFn>),
    Associated {
        #[serde(with = "serde_rc")]
        item: Arc<syn::ImplItemFn>,
        impl_generics: GenericParams,
        impl_bounds: Bounds,
    },
    TraitDefault {
        #[serde(with = "serde_rc")]
        item: Arc<syn::TraitItemFn>,
        trait_generics: GenericParams,
        trait_bounds: Bounds,
    },
    VariantConstructor {
        variant: EnumVariantDefinition,
        generics: Vec<Type>,
    },
    StructConstructor {
        struct_: StructDefinition,
        generics: Vec<Type>,
    },
}

impl FunctionImplementation {
    #[expect(dead_code)]
    pub fn signature(&self) -> Option<&syn::Signature> {
        match self {
            FunctionImplementation::Regular(item) => Some(&item.sig),
            FunctionImplementation::Associated { item, .. } => Some(&item.sig),
            FunctionImplementation::TraitDefault { item, .. } => Some(&item.sig),
            FunctionImplementation::VariantConstructor { .. }
            | FunctionImplementation::StructConstructor { .. } => None,
        }
    }

    pub fn arg_span(&self, index: usize) -> anyhow::Result<Cow<'_, Span>> {
        let span = match self {
            FunctionImplementation::Regular(item) => item
                .sig
                .inputs
                .get(index)
                .context("invalid argument index")?
                .span(),
            FunctionImplementation::Associated { item, .. } => item
                .sig
                .inputs
                .get(index)
                .context("invalid argument index")?
                .span(),
            FunctionImplementation::TraitDefault { item, .. } => item
                .sig
                .inputs
                .get(index)
                .context("invalid argument index")?
                .span(),
            FunctionImplementation::VariantConstructor { variant, .. } => {
                let FieldsDefinitionKind::Unnamed(args) = variant.fields() else {
                    bail!("expected unnamed args");
                };
                Cow::Borrowed(args.get(index).context("invalid argument index")?.span())
            }
            FunctionImplementation::StructConstructor { struct_, .. } => {
                let FieldsDefinitionKind::Unnamed(args) = struct_.fields() else {
                    bail!("expected unnamed args");
                };
                Cow::Borrowed(args.get(index).context("invalid argument index")?.span())
            }
        };
        Ok(span)
    }

    pub fn return_type_span(&self) -> Cow<'_, Span> {
        match self {
            FunctionImplementation::Regular(item) => match &item.sig.output {
                syn::ReturnType::Default => Cow::Borrowed(item.sig.ident.span()),
                syn::ReturnType::Type(_, type_) => type_.span(),
            },
            FunctionImplementation::Associated { item, .. } => match &item.sig.output {
                syn::ReturnType::Default => Cow::Borrowed(item.sig.ident.span()),
                syn::ReturnType::Type(_, type_) => type_.span(),
            },
            FunctionImplementation::TraitDefault { item, .. } => match &item.sig.output {
                syn::ReturnType::Default => Cow::Borrowed(item.sig.ident.span()),
                syn::ReturnType::Type(_, type_) => type_.span(),
            },
            FunctionImplementation::VariantConstructor { variant, .. } => {
                Cow::Borrowed(variant.ident().span())
            }
            FunctionImplementation::StructConstructor { struct_, .. } => {
                Cow::Borrowed(struct_.ident().span())
            }
        }
    }

    pub fn ident_span(&self) -> Cow<'_, Span> {
        match self {
            FunctionImplementation::Regular(item_fn) => item_fn.sig.inputs.span(),
            FunctionImplementation::Associated { item, .. } => item.sig.inputs.span(),
            FunctionImplementation::TraitDefault { item, .. } => item.sig.inputs.span(),
            FunctionImplementation::VariantConstructor { variant, .. } => {
                Cow::Borrowed(variant.ident().span())
            }
            FunctionImplementation::StructConstructor { struct_, .. } => {
                Cow::Borrowed(struct_.ident().span())
            }
        }
    }
}
