//! Functions.

use {
    crate::{
        bail1,
        builtins::BuiltinFn,
        context::InterpreterContext,
        definitions::{
            EnumVariantDefinition, FieldsDefinitionKind, StructDefinition, TypeParameter,
            as_mut_unwrap, bounds::Bounds, generic_param::TypeParameters,
        },
        error::{Context1, Error, ErrorLevel, Result},
        executor::{syn_return_type_to_type, syn_type_to_type},
        name_resolver::PathContext,
        parser::ItemFnNoBody,
        type_::Type,
        value::FnValue,
    },
    derivative::Derivative,
    derive_more::From,
    indexmap::IndexMap,
    parking_lot::{MappedMutexGuard, Mutex, MutexGuard},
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
        impl_params: TypeParameters,
    },
    TraitDefault {
        #[serde(with = "serde_rc")]
        item: Arc<syn::TraitItemFn>,
        trait_params: TypeParameters,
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
    generics: Vec<TypeParameter>,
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
        generics: Vec<TypeParameter>,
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

    pub fn definition(
        &self,
        context: &InterpreterContext,
        error_level: ErrorLevel,
    ) -> Result<FunctionDefinition> {
        let lock = self.definition_mut(context, error_level)?;
        Ok(lock.clone())
    }

    pub fn definition_mut(
        &self,
        context: &InterpreterContext,
        error_level: ErrorLevel,
    ) -> Result<MappedMutexGuard<'_, FunctionDefinition>> {
        let mut lock = self.0.definition.lock();
        if lock.is_some() {
            return Ok(MutexGuard::map(lock, as_mut_unwrap));
        }
        let definition =
            FunctionDefinition::parse(context, &self.0.fn_scope_path, &self.0.item, error_level)?;
        *lock = Some(definition);
        Ok(MutexGuard::map(lock, as_mut_unwrap))
    }
}

#[derive(Derivative, Clone, Serialize, Deserialize)]
#[derivative(Debug)]
struct FunctionDefinitionInner {
    ident: Ident,
    generics: TypeParameters,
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
        error_level: ErrorLevel,
    ) -> Result<Self> {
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
                    error_level,
                ),
                syn::FnArg::Receiver(receiver) => syn_type_to_type(
                    context,
                    fn_scope_path,
                    &receiver.ty,
                    PathContext::Declaration,
                    error_level,
                ),
            })
            .collect::<Result<Vec<_>>>()?;
        let return_type =
            syn_return_type_to_type(context, fn_scope_path, &item.sig().output, error_level)?;
        let generics = context
            .scopes
            .get(fn_scope_path)
            .map_err(Error::from_anyhow_shim)?
            .type_params
            .clone();
        let bounds = Bounds::parse(context, fn_scope_path, &item.sig().generics, error_level)?;
        Ok(FunctionDefinition::new(
            item.sig().ident.clone(),
            TypeParameters::new(generics, bounds),
            item.attrs().iter().any(|a| a.path().is_ident("test")),
            match item {
                FunctionItemKind::Regular(item) => {
                    FunctionImplementation::Regular(Arc::new(item.clone()))
                }
                FunctionItemKind::TraitDefault { item, trait_params } => {
                    FunctionImplementation::TraitDefault {
                        item: item.clone(),
                        trait_generics: trait_params.clone(),
                    }
                }
                FunctionItemKind::Associated { item, impl_params } => {
                    FunctionImplementation::Associated {
                        item: item.clone(),
                        impl_generics: impl_params.clone(),
                    }
                }
                FunctionItemKind::NoBody(item) => {
                    FunctionImplementation::NoBody(Arc::new(item.clone()))
                }
            },
            FnType::new(arguments, return_type),
            fn_scope_path.clone(),
        ))
    }

    pub fn new(
        ident: Ident,
        generics: TypeParameters,
        is_test: bool,
        implementation: FunctionImplementation,
        fn_type: FnType,
        fn_scope_path: ScopePath,
    ) -> Self {
        Self(Arc::new(FunctionDefinitionInner {
            ident,
            generics,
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

    pub fn generics(&self) -> &TypeParameters {
        &self.0.generics
    }

    pub fn impl_or_trait_generics(&self) -> Option<&TypeParameters> {
        match &self.0.implementation {
            FunctionImplementation::Associated { impl_generics, .. } => Some(impl_generics),
            FunctionImplementation::TraitDefault { trait_generics, .. } => Some(trait_generics),
            FunctionImplementation::Regular(_)
            | FunctionImplementation::VariantConstructor { .. }
            | FunctionImplementation::StructConstructor { .. }
            | FunctionImplementation::NoBody(_) => None,
        }
    }

    pub fn builtin(&self) -> Option<&BuiltinFn> {
        self.0.builtin.as_ref()
    }

    pub fn set_builtin(&mut self, builtin: Option<BuiltinFn>) {
        Arc::make_mut(&mut self.0).builtin = builtin;
    }

    pub fn substitute_params(
        &self,
        context: &InterpreterContext,
        span: &Span,
        mapping: &IndexMap<Type, Type>,
        error_level: ErrorLevel,
    ) -> Result<FunctionDefinition> {
        if mapping.is_empty() {
            return Ok(self.clone());
        }
        let new_generics =
            self.0
                .generics
                .substitute_params(context, span, mapping, error_level)?;

        let inner = FunctionDefinitionInner {
            ident: self.0.ident.clone(),
            generics: new_generics.clone(),
            is_test: self.is_test(),
            implementation: match &self.0.implementation {
                FunctionImplementation::Regular(item) => {
                    FunctionImplementation::Regular(item.clone())
                }
                FunctionImplementation::TraitDefault {
                    item,
                    trait_generics,
                } => FunctionImplementation::TraitDefault {
                    item: item.clone(),
                    trait_generics: trait_generics.substitute_params(
                        context,
                        span,
                        mapping,
                        error_level,
                    )?,
                },
                FunctionImplementation::Associated {
                    item,
                    impl_generics,
                } => FunctionImplementation::Associated {
                    item: item.clone(),
                    impl_generics: impl_generics.substitute_params(
                        context,
                        span,
                        mapping,
                        error_level,
                    )?,
                },
                FunctionImplementation::VariantConstructor(variant) => {
                    FunctionImplementation::VariantConstructor(variant.substitute_params(
                        context,
                        span,
                        mapping,
                        error_level,
                    )?)
                }
                FunctionImplementation::StructConstructor(struct_) => {
                    FunctionImplementation::StructConstructor(struct_.substitute_params(
                        context,
                        span,
                        mapping,
                        error_level,
                    )?)
                }
                FunctionImplementation::NoBody(item) => {
                    FunctionImplementation::NoBody(item.clone())
                }
            },
            fn_type: self
                .0
                .fn_type
                .substitute_params(context, span, mapping, error_level)?,
            fn_scope_path: self.0.fn_scope_path.clone(),
            builtin: self.0.builtin.clone(),
        };

        Ok(Self(Arc::new(inner)))
    }
}

#[derive(Derivative, Clone, Serialize, Deserialize)]
#[derivative(Debug)]
pub enum FunctionImplementation {
    Regular(#[serde(with = "serde_rc")] Arc<syn::ItemFn>),
    Associated {
        #[serde(with = "serde_rc")]
        #[derivative(Debug = "ignore")]
        item: Arc<syn::ImplItemFn>,
        impl_generics: TypeParameters,
    },
    TraitDefault {
        #[serde(with = "serde_rc")]
        #[derivative(Debug = "ignore")]
        item: Arc<syn::TraitItemFn>,
        trait_generics: TypeParameters,
    },
    VariantConstructor(EnumVariantDefinition),
    StructConstructor(StructDefinition),
    NoBody(#[serde(with = "serde_rc")] Arc<ItemFnNoBody>),
}

impl FunctionImplementation {
    pub fn signature(&self) -> Option<&syn::Signature> {
        match self {
            FunctionImplementation::Regular(item) => Some(&item.sig),
            FunctionImplementation::Associated { item, .. } => Some(&item.sig),
            FunctionImplementation::TraitDefault { item, .. } => Some(&item.sig),
            FunctionImplementation::NoBody(item) => Some(&item.sig),
            FunctionImplementation::VariantConstructor { .. }
            | FunctionImplementation::StructConstructor { .. } => None,
        }
    }

    pub fn block(&self) -> Option<&syn::Block> {
        match self {
            FunctionImplementation::Regular(item) => Some(&item.block),
            FunctionImplementation::Associated { item, .. } => Some(&item.block),
            FunctionImplementation::TraitDefault { item, .. } => item.default.as_ref(),
            FunctionImplementation::NoBody(_)
            | FunctionImplementation::VariantConstructor { .. }
            | FunctionImplementation::StructConstructor { .. } => None,
        }
    }

    pub fn arg_span(&self, index: usize) -> Result<Cow<'_, Span>> {
        let span = match self {
            FunctionImplementation::Regular(_)
            | FunctionImplementation::Associated { .. }
            | FunctionImplementation::TraitDefault { .. }
            | FunctionImplementation::NoBody(_) => self
                .signature()
                .context1(ErrorLevel::Detailed, "unexpected lack of signature")?
                .inputs
                .get(index)
                .context1(ErrorLevel::Detailed, "invalid argument index")?
                .span()
                .clone(),
            FunctionImplementation::VariantConstructor(variant) => {
                let FieldsDefinitionKind::Unnamed(args) = variant.fields() else {
                    bail1!(ErrorLevel::Detailed, "expected unnamed args");
                };
                Cow::Borrowed(
                    args.get(index)
                        .context1(ErrorLevel::Detailed, "invalid argument index")?
                        .span(),
                )
            }
            FunctionImplementation::StructConstructor(struct_) => {
                let FieldsDefinitionKind::Unnamed(args) = struct_.fields() else {
                    bail1!(ErrorLevel::Detailed, "expected unnamed args");
                };
                Cow::Borrowed(
                    args.get(index)
                        .context1(ErrorLevel::Detailed, "invalid argument index")?
                        .span(),
                )
            }
        };
        Ok(span)
    }

    pub fn return_type_span(&self) -> Cow<'_, Span> {
        match self {
            FunctionImplementation::Regular(_)
            | FunctionImplementation::Associated { .. }
            | FunctionImplementation::TraitDefault { .. }
            | FunctionImplementation::NoBody(_) => {
                let sig = self.signature().expect("unexpected lack of signature");
                match &sig.output {
                    syn::ReturnType::Default => Cow::Borrowed(sig.ident.span()),
                    syn::ReturnType::Type(_, type_) => type_.span(),
                }
            }
            FunctionImplementation::VariantConstructor(variant) => {
                Cow::Borrowed(variant.ident().span())
            }
            FunctionImplementation::StructConstructor(struct_) => {
                Cow::Borrowed(struct_.ident().span())
            }
        }
    }

    pub fn ident_span(&self) -> Cow<'_, Span> {
        match self {
            FunctionImplementation::Regular(item) => item.sig.inputs.span(),
            FunctionImplementation::Associated { item, .. } => item.sig.inputs.span(),
            FunctionImplementation::TraitDefault { item, .. } => item.sig.inputs.span(),
            FunctionImplementation::NoBody(item) => item.sig.inputs.span(),
            FunctionImplementation::VariantConstructor(variant) => {
                Cow::Borrowed(variant.ident().span())
            }
            FunctionImplementation::StructConstructor(struct_) => {
                Cow::Borrowed(struct_.ident().span())
            }
        }
    }
}
