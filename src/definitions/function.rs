//! Functions.

use {
    crate::{
        analysis::{FunctionAnalysisInput, FunctionBody, SynFn},
        bail,
        builtins::BuiltinFn,
        definitions::{
            EnumVariantDefinition, StructDefinition, StructOrVariantDefinition, TraitInstance,
            TypeParameter, generic_param::TypeParameters, trait_::instantiated_trait,
        },
        error::{Context, Error, ErrorId, ErrorLevel, Result},
        executable,
        parser::ItemFnNoBody,
        path_resolver::PathContext,
        scope_path::ScopePath,
        scopes::Definitions,
        scopes::TraitRequest,
        type_::{FnType, Type},
        type_inference::{syn_return_type_to_type, syn_type_to_type},
    },
    derivative::Derivative,
    derive_more::From,
    indexmap::IndexMap,
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
    std::{
        borrow::Cow,
        hash::{Hash, Hasher},
        sync::Arc,
    },
    syn::Ident,
};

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

    pub fn has_receiver_argument(&self) -> bool {
        let sig = self.sig();
        matches!(sig.inputs.first(), Some(syn::FnArg::Receiver(_)))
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
        }))
    }

    pub fn ident(&self) -> &Ident {
        &self.0.item.sig().ident
    }

    pub fn syn_generics(&self) -> &syn::Generics {
        &self.0.item.sig().generics
    }

    pub fn fn_scope_path(&self) -> &ScopePath {
        &self.0.fn_scope_path
    }

    pub fn definition(
        &self,
        context: Definitions<'_>,
        error_level: ErrorLevel,
    ) -> Result<FunctionDefinition> {
        let path = &self.0.fn_scope_path;
        context
            .package_definitions(path.package_id())?
            .functions
            .get_or_parse(
                path,
                || {
                    Error::new(
                        ErrorId::CyclicDefinition,
                        self.ident(),
                        format!("cannot resolve function `{path}` because it depends on itself"),
                        "cyclic definition",
                        error_level,
                    )
                },
                || FunctionDefinition::parse(context, path, &self.0.item, error_level),
            )
    }

    /// Resolve this function and patch the memoized definition in place.
    ///
    /// Used to install a native implementation over `core`'s. `f` must not resolve anything.
    pub fn modify_definition<R>(
        &self,
        context: Definitions<'_>,
        error_level: ErrorLevel,
        f: impl FnOnce(&mut FunctionDefinition) -> Result<R>,
    ) -> Result<R> {
        let path = &self.0.fn_scope_path;
        context
            .package_definitions(path.package_id())?
            .functions
            .modify(
                path,
                || {
                    Error::new(
                        ErrorId::CyclicDefinition,
                        self.ident(),
                        format!("cannot resolve function `{path}` because it depends on itself"),
                        "cyclic definition",
                        error_level,
                    )
                },
                || FunctionDefinition::parse(context, path, &self.0.item, error_level),
                f,
            )
    }
}

#[derive(Derivative, Clone, Serialize, Deserialize)]
#[derivative(Debug)]
struct FunctionDefinitionInner {
    ident: Ident,
    impl_or_trait_params: Option<TypeParameters>,
    type_params: TypeParameters,
    is_test: bool,
    implementation: FunctionImplementation,
    has_receiver_argument: bool,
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
        context: Definitions<'_>,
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
                    PathContext::Regular,
                    error_level,
                ),
                syn::FnArg::Receiver(receiver) => syn_type_to_type(
                    context,
                    fn_scope_path,
                    &receiver.ty,
                    PathContext::Regular,
                    error_level,
                ),
            })
            .collect::<Result<Vec<_>>>()?;
        let return_type =
            syn_return_type_to_type(context, fn_scope_path, &item.sig().output, error_level)?;
        let generics = context.scopes.get(fn_scope_path)?.type_params.clone();
        let bounds = context.scope_bounds(fn_scope_path, error_level)?;

        let impl_or_trait_params = match item {
            FunctionItemKind::Regular(_) | FunctionItemKind::NoBody(_) => None,
            FunctionItemKind::TraitDefault { trait_params, .. } => Some(trait_params.clone()),
            FunctionItemKind::Associated { impl_params, .. } => Some(impl_params.clone()),
        };

        let generics = TypeParameters::new(generics, bounds);
        let fn_type = FnType::new(arguments, return_type);
        let implementation = match item {
            FunctionItemKind::Regular(_)
            | FunctionItemKind::Associated { .. }
            | FunctionItemKind::TraitDefault { .. } => {
                let syn_repr: SynFn = match item {
                    FunctionItemKind::Regular(item_fn) => item_fn.clone().into(),
                    FunctionItemKind::Associated { item, .. } => (**item).clone().into(),
                    FunctionItemKind::TraitDefault { item, .. } => (**item).clone().into(),
                    FunctionItemKind::NoBody(_) => {
                        unreachable!()
                    }
                };
                let input = FunctionAnalysisInput::new(
                    Arc::new(syn_repr),
                    generics.clone(),
                    impl_or_trait_params.clone(),
                    fn_type.clone(),
                    fn_scope_path.clone(),
                );
                FunctionImplementation::Regular(input)
            }
            FunctionItemKind::NoBody(item) => FunctionImplementation::NoBody(item.clone().into()),
        };

        Ok(FunctionDefinition(Arc::new(FunctionDefinitionInner {
            ident: item.sig().ident.clone(),
            impl_or_trait_params,
            type_params: generics,
            is_test: item.attrs().iter().any(|a| a.path().is_ident("test")),
            implementation,
            has_receiver_argument: item.has_receiver_argument(),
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
        definition: StructOrVariantDefinition,
        fn_type: FnType,
        fn_scope_path: ScopePath,
    ) -> Self {
        Self(Arc::new(FunctionDefinitionInner {
            implementation: match &definition {
                StructOrVariantDefinition::Struct(definition) => {
                    FunctionImplementation::StructConstructor(definition.clone())
                }
                StructOrVariantDefinition::Variant(definition) => {
                    FunctionImplementation::VariantConstructor(definition.clone())
                }
            },
            ident,
            impl_or_trait_params: None,
            type_params: generics,
            is_test,
            has_receiver_argument: false,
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

    pub fn type_params(&self) -> &TypeParameters {
        &self.0.type_params
    }

    pub fn impl_or_trait_params(&self) -> Option<&TypeParameters> {
        self.0.impl_or_trait_params.as_ref()
    }

    pub fn impl_or_trait_generics_mut(&mut self) -> Option<&mut TypeParameters> {
        Arc::make_mut(&mut self.0).impl_or_trait_params.as_mut()
    }

    pub fn builtin(&self) -> Option<&BuiltinFn> {
        self.0.builtin.as_ref()
    }

    pub fn set_builtin(&mut self, builtin: Option<BuiltinFn>) {
        Arc::make_mut(&mut self.0).builtin = builtin;
    }

    pub fn substitute_params(
        &self,
        context: Definitions<'_>,
        span: &Span,
        mapping: &IndexMap<Type, Type>,
        known_impl: Option<&(Type, TraitInstance)>,
        error_level: ErrorLevel,
    ) -> Result<FunctionDefinition> {
        if mapping.is_empty() {
            return Ok(self.clone());
        }
        let new_generics =
            self.0
                .type_params
                .substitute_params(context, span, mapping, None, error_level)?;

        let inner = FunctionDefinitionInner {
            ident: self.0.ident.clone(),
            impl_or_trait_params: self
                .0
                .impl_or_trait_params
                .as_ref()
                .map(|params| {
                    params.substitute_params(context, span, mapping, known_impl, error_level)
                })
                .transpose()?,
            type_params: new_generics.clone(),
            is_test: self.is_test(),
            implementation: self.0.implementation.substitute_params(
                context,
                span,
                mapping,
                error_level,
            )?,
            has_receiver_argument: self.0.has_receiver_argument,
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
        context: Definitions<'_>,
        span: &Span,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        if !self.0.implementation.is_trait_default() {
            return Ok(self);
        }
        let Some(trait_generics) = &self.0.impl_or_trait_params else {
            return Ok(self);
        };
        let Some((self_type, trait_instance)) = instantiated_trait(context, trait_generics)? else {
            return Ok(self);
        };

        let trait_impl = context.trait_impl(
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

    // Superseded by the executable representation; removed with the rest of the old path.
    #[allow(dead_code)]
    pub fn analyzed_body(
        &self,
        context: Definitions<'_>,
        error_level: ErrorLevel,
    ) -> Result<FunctionBody> {
        let FunctionImplementation::Regular(input) = &self.0.implementation else {
            bail!(ErrorLevel::Detailed, "not a regular function");
        };

        let mapping = self.instantiation_mapping();
        let body = self.generic_body(context, input, error_level)?;
        body.substitute_params(context, self.0.ident.span(), &mapping, error_level)
    }

    /// The body execution runs, instantiated for this call site.
    pub fn lowered_body(
        &self,
        context: Definitions<'_>,
        error_level: ErrorLevel,
    ) -> Result<executable::Body> {
        let FunctionImplementation::Regular(input) = &self.0.implementation else {
            bail!(ErrorLevel::Detailed, "not a regular function");
        };
        let mapping = self.instantiation_mapping();
        let path = &self.0.fn_scope_path;
        // Lowering happens once per function; only the substitution is per call site.
        let body = context
            .package_definitions(path.package_id())?
            .lowered_bodies
            .get_or_parse(
                path,
                || self.cyclic_body_error(path, error_level),
                || self.generic_body(context, input, error_level)?.lower(),
            )?;
        body.substitute_params(context, self.0.ident.span(), &mapping, error_level)
    }

    /// The analysed body before any type arguments are applied.
    fn generic_body(
        &self,
        context: Definitions<'_>,
        input: &FunctionAnalysisInput,
        error_level: ErrorLevel,
    ) -> Result<FunctionBody> {
        // Only the generic body is cached; each call site substitutes its own type
        // arguments into a clone of it.
        let path = &self.0.fn_scope_path;
        context
            .package_definitions(path.package_id())?
            .function_bodies
            .get_or_parse(
                path,
                || self.cyclic_body_error(path, error_level),
                || FunctionBody::parse(context, input),
            )
    }

    fn cyclic_body_error(&self, path: &ScopePath, error_level: ErrorLevel) -> Error {
        Error::new(
            ErrorId::CyclicDefinition,
            &self.0.ident,
            format!("cannot analyze body of `{path}` because it depends on itself"),
            "cyclic definition",
            error_level,
        )
    }

    /// The type arguments this call site supplies for the function's own parameters and,
    /// for a method, its impl's.
    fn instantiation_mapping(&self) -> IndexMap<Type, Type> {
        let mut mapping = self
            .0
            .type_params
            .current_mapping()
            .map(|(t, v)| (Type::GenericParameter(t), v))
            .collect::<IndexMap<_, _>>();
        if let Some(impl_generics) = &self.0.impl_or_trait_params {
            mapping.extend(
                impl_generics
                    .current_mapping()
                    .map(|(t, v)| (Type::GenericParameter(t), v)),
            );
        }
        mapping
    }

    pub fn has_receiver_argument(&self) -> bool {
        self.0.has_receiver_argument
    }

    pub fn addr(&self) -> usize {
        Arc::as_ptr(&self.0).addr()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[allow(clippy::large_enum_variant)]
pub enum FunctionImplementation {
    Regular(FunctionAnalysisInput),
    VariantConstructor(EnumVariantDefinition),
    StructConstructor(StructDefinition),
    NoBody(#[serde(with = "serde_rc")] Arc<ItemFnNoBody>),
}

impl FunctionImplementation {
    pub fn substitute_params(
        &self,
        context: Definitions<'_>,
        span: &Span,
        mapping: &IndexMap<Type, Type>,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        match self {
            Self::Regular(input) => Ok(Self::Regular(input.clone())),
            Self::VariantConstructor(definition) => Ok(Self::VariantConstructor(
                definition.substitute_params(context, span, mapping, error_level)?,
            )),
            Self::StructConstructor(definition) => Ok(Self::StructConstructor(
                definition.substitute_params(context, span, mapping, error_level)?,
            )),
            Self::NoBody(item) => Ok(Self::NoBody(item.clone())),
        }
    }

    pub fn is_trait_default(&self) -> bool {
        if let Self::Regular(input) = self {
            input.is_trait_default()
        } else {
            false
        }
    }

    pub fn return_type_span(&self) -> Cow<'_, Span> {
        match self {
            FunctionImplementation::Regular(input) => input.return_type_span(),
            FunctionImplementation::VariantConstructor(definition) => {
                Cow::Borrowed(definition.ident().span())
            }
            FunctionImplementation::StructConstructor(definition) => {
                Cow::Borrowed(definition.ident().span())
            }
            FunctionImplementation::NoBody(item) => Cow::Borrowed(item.sig.ident.span()),
        }
    }

    pub fn arguments_span(&self) -> Cow<'_, Span> {
        match self {
            FunctionImplementation::Regular(input) => input.arguments_span(),
            FunctionImplementation::VariantConstructor(definition) => {
                Cow::Borrowed(definition.ident().span())
            }
            FunctionImplementation::StructConstructor(definition) => {
                Cow::Borrowed(definition.ident().span())
            }
            FunctionImplementation::NoBody(item) => Cow::Borrowed(item.sig.ident.span()),
        }
    }
}
