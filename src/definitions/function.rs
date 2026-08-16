//! Functions.

use {
    crate::{
        analysis::{FunctionAnalysisInput, FunctionBody, SynFn},
        bail,
        builtins::BuiltinFn,
        context::InterpreterContext,
        definitions::{
            EnumVariantDefinition, FieldsDefinitionKind, StructDefinition, TypeParameter,
            as_mut_unwrap, bounds::Bounds, generic_param::TypeParameters,
            trait_::instantiated_trait,
        },
        error::{Context, ErrorLevel, Result},
        executor::{syn_return_type_to_type, syn_type_to_type},
        name_resolver::PathContext,
        parser::ItemFnNoBody,
        scopes::TraitRequest,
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
    implementation2: FunctionImplementation2,
    fn_type: FnType,
    /// Definition scope. Used as the scope for the block when executing the function.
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
        let generics = context.scopes.get(fn_scope_path)?.type_params.clone();
        let bounds = Bounds::parse(context, fn_scope_path, &item.sig().generics, error_level)?;
        context
            .scopes
            .get(fn_scope_path)?
            .set_bounds(bounds.clone());

        let implementation = match item {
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
        };

        let generics = TypeParameters::new(generics, bounds);
        let fn_type = FnType::new(arguments, return_type);
        let implementation2 = match &implementation {
            FunctionImplementation::Regular(_)
            | FunctionImplementation::Associated { .. }
            | FunctionImplementation::TraitDefault { .. } => {
                let syn_repr: SynFn = match &implementation {
                    FunctionImplementation::Regular(item_fn) => (**item_fn).clone().into(),
                    FunctionImplementation::Associated { item, .. } => (**item).clone().into(),
                    FunctionImplementation::TraitDefault { item, .. } => (**item).clone().into(),
                    FunctionImplementation::VariantConstructor(_)
                    | FunctionImplementation::StructConstructor(_)
                    | FunctionImplementation::NoBody(_) => {
                        bail!(ErrorLevel::Detailed, "invalid function kind")
                    }
                };
                let input = FunctionAnalysisInput {
                    syn_repr: Arc::new(syn_repr),
                    generics: generics.clone(),
                    impl_or_trait_generics: implementation.impl_or_trait_generics().cloned(),
                    fn_type: fn_type.clone(),
                    fn_scope_path: fn_scope_path.clone(),
                };
                FunctionImplementation2::Regular(input, Arc::new(Mutex::new(None)))
            }
            FunctionImplementation::VariantConstructor(_)
            | FunctionImplementation::StructConstructor(_) => unreachable!(),
            FunctionImplementation::NoBody(item) => FunctionImplementation2::NoBody(item.clone()),
        };
        Ok(FunctionDefinition(Arc::new(FunctionDefinitionInner {
            ident: item.sig().ident.clone(),
            generics,
            is_test: item.attrs().iter().any(|a| a.path().is_ident("test")),
            implementation,
            implementation2,
            fn_type,
            fn_scope_path: fn_scope_path.clone(),
            builtin: None,
        })))
    }

    // TODO: refactor
    pub fn new_from_struct_or_variant(
        ident: Ident,
        generics: TypeParameters,
        is_test: bool,
        implementation: FunctionImplementation,
        fn_type: FnType,
        fn_scope_path: ScopePath,
    ) -> Self {
        Self(Arc::new(FunctionDefinitionInner {
            implementation2: match &implementation {
                FunctionImplementation::Regular(_)
                | FunctionImplementation::Associated { .. }
                | FunctionImplementation::TraitDefault { .. } => {
                    panic!("invalid implementation kind");
                }
                FunctionImplementation::VariantConstructor(definition) => {
                    FunctionImplementation2::VariantConstructor(definition.clone())
                }
                FunctionImplementation::StructConstructor(definition) => {
                    FunctionImplementation2::StructConstructor(definition.clone())
                }
                FunctionImplementation::NoBody(item) => {
                    FunctionImplementation2::NoBody(item.clone())
                }
            },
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

    pub fn implementation2(&self) -> &FunctionImplementation2 {
        &self.0.implementation2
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
        self.0.implementation.impl_or_trait_generics()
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
            implementation2: self.0.implementation2.substitute_params(
                context,
                span,
                mapping,
                error_level,
            )?,
            fn_type: self
                .0
                .fn_type
                .substitute_params(context, span, mapping, error_level)?,
            fn_scope_path: self.0.fn_scope_path.clone(),
            builtin: self.0.builtin.clone(),
        };

        Self(Arc::new(inner)).resolve_trait_item(context, span, error_level)
    }

    /// Replace a trait item with the one its implementation provides, once `Self` is
    /// known.
    ///
    /// A trait item is a placeholder: the code that runs lives in the `impl` for the
    /// concrete type. Doing this here means execution only ever sees items that have an
    /// implementation behind them.
    fn resolve_trait_item(
        self,
        context: &InterpreterContext,
        span: &Span,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        let Some(trait_generics) = self.0.implementation.trait_generics() else {
            return Ok(self);
        };
        let Some((self_type, trait_instance)) = instantiated_trait(context, trait_generics)? else {
            return Ok(self);
        };

        let trait_impl = context.scopes.trait_impl(
            context,
            &self_type,
            TraitRequest::Instance(&trait_instance),
            span,
            error_level,
        )?;
        match trait_impl.item(&self.0.ident) {
            // The implementation overrides this item.
            Ok(item) => Ok(item
                .as_method()
                .context(ErrorLevel::Detailed, "trait item is not a method")?
                .as_function()
                .clone()),
            // It doesn't, so the trait's own default is what runs.
            Err(_) => Ok(self),
        }
    }

    pub fn analyzed_body(
        &self,
        context: &InterpreterContext,
        error_level: ErrorLevel,
    ) -> Result<FunctionBody> {
        let FunctionImplementation2::Regular(input, body) = &self.0.implementation2 else {
            bail!(ErrorLevel::Detailed, "not a regular function");
        };

        let mut mapping = self
            .0
            .generics
            .current_mapping()
            .map(|(t, v)| (Type::GenericParameter(t), v))
            .collect::<IndexMap<_, _>>();
        if let Some(impl_generics) = self.0.implementation.impl_or_trait_generics() {
            mapping.extend(
                impl_generics
                    .current_mapping()
                    .map(|(t, v)| (Type::GenericParameter(t), v)),
            );
        }

        let mut lock = body.lock();
        if let Some(value) = &*lock {
            return value.substitute_params(context, self.0.ident.span(), &mapping, error_level);
        }
        let value = FunctionBody::parse(context, input)?;

        let output = value.substitute_params(context, self.0.ident.span(), &mapping, error_level);
        *lock = Some(value);
        output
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

#[derive(Debug, Clone, Serialize, Deserialize)]
#[allow(clippy::large_enum_variant)]
pub enum FunctionImplementation2 {
    Regular(
        FunctionAnalysisInput,
        #[serde(with = "serde_rc")] Arc<Mutex<Option<FunctionBody>>>,
    ),
    VariantConstructor(EnumVariantDefinition),
    StructConstructor(StructDefinition),
    NoBody(#[serde(with = "serde_rc")] Arc<ItemFnNoBody>),
}

impl FunctionImplementation2 {
    pub fn substitute_params(
        &self,
        context: &InterpreterContext,
        span: &Span,
        mapping: &IndexMap<Type, Type>,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        match self {
            Self::Regular(input, body) => Ok(Self::Regular(input.clone(), body.clone())),
            Self::VariantConstructor(definition) => Ok(Self::VariantConstructor(
                definition.substitute_params(context, span, mapping, error_level)?,
            )),
            Self::StructConstructor(definition) => Ok(Self::StructConstructor(
                definition.substitute_params(context, span, mapping, error_level)?,
            )),
            Self::NoBody(item) => Ok(Self::NoBody(item.clone())),
        }
    }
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

    #[allow(dead_code)]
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
                .context(ErrorLevel::Detailed, "unexpected lack of signature")?
                .inputs
                .get(index)
                .context(ErrorLevel::Detailed, "invalid argument index")?
                .span()
                .clone(),
            FunctionImplementation::VariantConstructor(variant) => {
                let FieldsDefinitionKind::Unnamed(args) = variant.fields() else {
                    bail!(ErrorLevel::Detailed, "expected unnamed args");
                };
                Cow::Borrowed(
                    args.get(index)
                        .context(ErrorLevel::Detailed, "invalid argument index")?
                        .span(),
                )
            }
            FunctionImplementation::StructConstructor(struct_) => {
                let FieldsDefinitionKind::Unnamed(args) = struct_.fields() else {
                    bail!(ErrorLevel::Detailed, "expected unnamed args");
                };
                Cow::Borrowed(
                    args.get(index)
                        .context(ErrorLevel::Detailed, "invalid argument index")?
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

    /// Generic parameters of the trait this item belongs to, if it is a trait item.
    ///
    /// An item of an `impl` block is not a trait item even when the block implements a
    /// trait: it already is the implementation.
    pub fn trait_generics(&self) -> Option<&TypeParameters> {
        match self {
            FunctionImplementation::TraitDefault { trait_generics, .. } => Some(trait_generics),
            FunctionImplementation::Associated { .. }
            | FunctionImplementation::Regular(_)
            | FunctionImplementation::VariantConstructor { .. }
            | FunctionImplementation::StructConstructor { .. }
            | FunctionImplementation::NoBody(_) => None,
        }
    }

    pub fn impl_or_trait_generics(&self) -> Option<&TypeParameters> {
        match self {
            FunctionImplementation::Associated { impl_generics, .. } => Some(impl_generics),
            FunctionImplementation::TraitDefault { trait_generics, .. } => Some(trait_generics),
            FunctionImplementation::Regular(_)
            | FunctionImplementation::VariantConstructor { .. }
            | FunctionImplementation::StructConstructor { .. }
            | FunctionImplementation::NoBody(_) => None,
        }
    }
}
