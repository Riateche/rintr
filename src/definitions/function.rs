//! Functions.

use {
    crate::{
        bail,
        builtins::{self, BuiltinFn},
        definitions::{
            EnumVariantDefinition, ImplOrTraitInfo, Knowns, ParamMapping, Parameter,
            ParameterValue, StructDefinition, StructOrVariantDefinition, SubstitutionContext,
            TraitInstance,
            elision::{Elision, name_remaining_lifetimes},
            impl_trait::replace_impl_trait,
            parameter::Parameters,
            trait_impl::most_specific_impl,
        },
        ensure,
        error::{Context, Error, ErrorId, ErrorLevel, Result, WithErrSpan, unsupported},
        execution,
        global_caches::FunctionBodyInstantiation,
        package_id::CORE_PACKAGE_ID,
        packages::{Definitions, TraitRequest},
        path_resolver::PathContext,
        scope_path::{ScopePath, ScopePathComponent},
        scoped::{self, ClosureSpans},
        type_::{
            ClosureType, FnType, PointerType, Region, StructType, TupleType, Type,
            TypeParseContext, missing_lifetime_specifier, syn_return_type_to_type,
            syn_type_to_type,
        },
        type_check::{
            ClosureKind, FunctionAnalysisInput, FunctionBody, SynFn, fn_pointer_redirect_fn,
        },
        well_known::WELL_KNOWN,
    },
    derive_more::From,
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
    std::{
        borrow::Cow,
        hash::{Hash, Hasher},
        iter::once,
        sync::{Arc, LazyLock},
    },
    syn::{Ident, spanned::Spanned},
    tracing::warn,
};

#[derive(derive_more::Debug, Clone, PartialEq, From, Serialize, Deserialize)]
pub enum FunctionItemKind {
    Regular(
        #[serde(with = "serde_rc")]
        #[debug(skip)]
        Arc<syn::ItemFn>,
    ),
    Foreign(
        #[serde(with = "serde_rc")]
        #[debug(skip)]
        Arc<syn::ForeignItemFn>,
    ),
    Associated(
        #[serde(with = "serde_rc")]
        #[debug(skip)]
        Arc<syn::ImplItemFn>,
    ),
    TraitDefault(
        #[serde(with = "serde_rc")]
        #[debug(skip)]
        Arc<syn::TraitItemFn>,
    ),
}

impl FunctionItemKind {
    pub fn sig(&self) -> &syn::Signature {
        match self {
            FunctionItemKind::Regular(item) => &item.sig,
            FunctionItemKind::Foreign(item) => &item.sig,
            FunctionItemKind::Associated(item) => &item.sig,
            FunctionItemKind::TraitDefault(item) => &item.sig,
        }
    }

    pub fn has_receiver_argument(&self) -> bool {
        let sig = self.sig();
        matches!(sig.inputs.first(), Some(syn::FnArg::Receiver(_)))
    }

    /// The function's body, for the kinds that have one.
    pub fn block(&self) -> Option<&syn::Block> {
        match self {
            FunctionItemKind::Regular(item) => item.block.as_deref(),
            FunctionItemKind::Associated(item) => Some(&item.block),
            FunctionItemKind::TraitDefault(item) => item.default.as_ref(),
            FunctionItemKind::Foreign(_) => None,
        }
    }

    pub fn attrs(&self) -> &[syn::Attribute] {
        match self {
            FunctionItemKind::Regular(item) => &item.attrs,
            FunctionItemKind::Foreign(item) => &item.attrs,
            FunctionItemKind::Associated(item) => &item.attrs,
            FunctionItemKind::TraitDefault(item) => &item.attrs,
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct FunctionItemInner {
    fn_scope_path: ScopePath,
    item: FunctionItemKind,
    params: Vec<Parameter>,
    /// The function's body, as built by scope initialization.
    ///
    /// `None` for a declaration without one: a `extern` block's function, or one parsed
    /// from a signature alone.
    #[serde(with = "serde_rc")]
    body: Option<Arc<scoped::Block>>,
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
        params: Vec<Parameter>,
        item: impl Into<FunctionItemKind>,
        body: Option<scoped::Block>,
    ) -> Self {
        Self(Arc::new(FunctionItemInner {
            fn_scope_path,
            params,
            item: item.into(),
            body: body.map(Arc::new),
        }))
    }

    pub fn ident(&self) -> &Ident {
        &self.0.item.sig().ident
    }

    pub fn sig(&self) -> &syn::Signature {
        self.0.item.sig()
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
            .package_caches(path.package_id())?
            .functions
            .get_or_compute(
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
                || {
                    FunctionDefinition::parse(
                        context,
                        path,
                        None,
                        &self.0.item,
                        self.0.body.as_ref(),
                        error_level,
                    )
                },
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
        context.package_caches(path.package_id())?.functions.modify(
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
            || {
                FunctionDefinition::parse(
                    context,
                    path,
                    None,
                    &self.0.item,
                    self.0.body.as_ref(),
                    error_level,
                )
            },
            f,
        )
    }
}

/// The lifetimes that are written where a function is named, as in
/// `Vec::<&'a str>::with_capacity::<>(1)` or `f::<'a>()`.
///
/// A [`FunctionDefinition`] does not have them: it is the same definition whatever
/// lifetimes it is used with. So they are kept beside it, by whatever names the function,
/// for the borrow checker.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct WrittenGenerics {
    /// The type the function is named through, if it is written with a lifetime: the
    /// `Self` of the `impl` or the trait the function is in.
    pub self_type: Option<Type>,
    /// The generic arguments written for the function itself, if one is written with a
    /// lifetime: a value for each of its parameters.
    pub arguments: Option<Vec<ParameterValue>>,
}

impl WrittenGenerics {
    /// Whether no lifetime is written.
    pub fn is_empty(&self) -> bool {
        self.self_type.is_none() && self.arguments.is_none()
    }

    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        if self.is_empty() {
            return Ok(Self::default());
        }
        let self_type = self.self_type.as_ref();
        let arguments = self.arguments.as_ref();
        Ok(Self {
            self_type: self_type
                .map(|type_| type_.substitute_params(context))
                .transpose()?,
            arguments: arguments
                .map(|values| {
                    let values = values.iter();
                    values
                        .map(|value| value.substitute_params(context))
                        .collect::<Result<_>>()
                })
                .transpose()?,
        })
    }
}

#[derive(derive_more::Debug, Clone, Serialize, Deserialize)]
struct FunctionDefinitionInner {
    ident: Ident,
    impl_or_trait_params: Option<Parameters>,
    self_type: Option<Type>,
    trait_instance: Option<TraitInstance>,
    params: Parameters,
    knowns: Knowns,
    is_test: bool,
    /// `#[track_caller]`: calls made from this function report the call site this function
    /// was given, rather than their own. See [`CallerLocation`](crate::execution::CallerLocation).
    is_track_caller: bool,
    implementation: FunctionImplementation,
    has_receiver_argument: bool,
    fn_type: FnType,
    /// Whether the source declares the function: false for a closure, a constructor or
    /// drop code.
    is_declared: bool,
    /// The function as the source declares it, if this is that function with values put
    /// in place of generic parameters: see [`FunctionDefinition::declaration`].
    declaration: Option<FunctionDefinition>,
    /// Definition scope. Used as the scope for the block when executing the function.
    fn_scope_path: ScopePath,
    /// Native implementation of the method.
    /// `builtin` takes precedence over `implementation`.
    #[serde(skip)]
    #[debug(skip)]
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

static DROP_IN_PLACE_SCOPE_PATH: LazyLock<ScopePath> = LazyLock::new(|| {
    ScopePath::new_package_root(CORE_PACKAGE_ID.clone())
        .join(ScopePathComponent::Module(Ident::new(
            "ptr",
            Span::call_site(),
        )))
        .join(ScopePathComponent::Function(Ident::new(
            "drop_in_place",
            Span::call_site(),
        )))
});

/// What a closure inherits from the item it is written in.
///
/// Its capture struct and its `Fn`/`FnMut`/`FnOnce` methods are generic over the same
/// parameters, and its body relies on the same bounds, so each call site instantiates the
/// closure the way it instantiates the item around it.
#[derive(Debug, Clone)]
pub struct EnclosingGenerics {
    pub params: Parameters,
    pub knowns: Knowns,
}

impl FunctionDefinition {
    pub fn parse(
        context: Definitions<'_>,
        fn_scope_path: &ScopePath,
        impl_or_trait_info: Option<&ImplOrTraitInfo>,
        item: &FunctionItemKind,
        body: Option<&Arc<scoped::Block>>,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        // Resolved before the signature below, which needs them: an argument or return
        // type may be an associated type such as `<T as Tr>::Item`, only resolvable under
        // the function's own bounds.
        let impl_or_trait_knowns = impl_or_trait_info
            .map(|i| i.knowns.clone())
            .unwrap_or_default();
        // These include what the `impl Trait` arguments are written with.
        let bounds = context.scope_bounds(fn_scope_path, &impl_or_trait_knowns, error_level)?;
        let knowns = bounds
            .clone()
            .with_item_bounds(context, &impl_or_trait_knowns, error_level)
            .to_knowns_with(&impl_or_trait_knowns);
        // Each `impl Trait` argument is replaced by the parameter that stands for it as the
        // signature is read, so nothing below ever sees one. Scope initialization declared
        // those parameters, so the rewritten type resolves to them by name.
        let mut impl_traits = Vec::new();
        // A lifetime that the signature leaves out is decided as the types are read: see
        // `Elision`.
        let mut elision = Elision::for_signature();
        let arguments = item
            .sig()
            .inputs
            .iter()
            .map(|arg| {
                let type_ = match arg {
                    syn::FnArg::Typed(pat_type) => {
                        replace_impl_trait(&pat_type.ty, &mut impl_traits)
                    }
                    syn::FnArg::Receiver(receiver) => receiver_type(receiver, error_level)?,
                };
                elision.set_receiver(matches!(arg, syn::FnArg::Receiver(_)));
                let type_ = syn_type_to_type(
                    context,
                    fn_scope_path,
                    &type_,
                    PathContext::Regular,
                    &knowns,
                    &mut TypeParseContext::with_elision(&mut elision),
                    error_level,
                );
                elision.set_receiver(false);
                type_
            })
            .collect::<Result<Vec<_>>>()?;
        elision.start_return_type();
        let return_type = syn_return_type_to_type(
            context,
            fn_scope_path,
            &item.sig().output,
            &knowns,
            &mut TypeParseContext::with_elision(&mut elision),
            error_level,
        )?;
        // A lifetime the return type leaves out has to come from somewhere.
        if elision.is_required_lifetime_missing()
            && let syn::ReturnType::Type(_, return_type) = &item.sig().output
        {
            bail!(missing_lifetime_specifier(return_type, error_level));
        }
        let (arguments, return_type) = name_remaining_lifetimes(arguments, return_type, &elision);
        let scope = context.item_graph.scope(fn_scope_path)?;
        // Item bounds are what the body may assume, not requirements on the caller, so they
        // stay out of `params`.
        let params = scope.params.clone();
        let params = Parameters::new_without_defaults(params, bounds);
        let is_unsafe = match item {
            // An item of an `extern` block is unsafe to use unless it is declared `safe`.
            FunctionItemKind::Foreign(item) => !matches!(item.sig.safety, syn::Safety::Safe(_)),
            FunctionItemKind::Regular(_)
            | FunctionItemKind::Associated(_)
            | FunctionItemKind::TraitDefault(_) => {
                matches!(item.sig().safety, syn::Safety::Unsafe(_))
            }
        };
        let fn_type = FnType::new(arguments, return_type).with_unsafe(is_unsafe);
        let implementation = match item {
            // A bodiless declaration of a compiler intrinsic: `fn abort() -> !;`.
            FunctionItemKind::Regular(item) if item.block.is_none() => {
                FunctionImplementation::NoBody(item.clone())
            }
            FunctionItemKind::Regular(_)
            | FunctionItemKind::Associated { .. }
            | FunctionItemKind::TraitDefault { .. } => {
                let syn_repr: SynFn = match item {
                    FunctionItemKind::Regular(item) => item.clone().into(),
                    FunctionItemKind::Associated(item) => item.clone().into(),
                    FunctionItemKind::TraitDefault(item) => item.clone().into(),
                    FunctionItemKind::Foreign(_) => unreachable!(),
                };
                let input = FunctionAnalysisInput::new(
                    syn_repr,
                    body.cloned(),
                    params.clone(),
                    impl_or_trait_info.map(|i| i.params.clone()),
                    knowns.clone(),
                    fn_type.clone(),
                    fn_scope_path.clone(),
                );
                FunctionImplementation::Regular(input)
            }
            FunctionItemKind::Foreign(item) => FunctionImplementation::Foreign(item.clone()),
        };

        Ok(FunctionDefinition(Arc::new(FunctionDefinitionInner {
            ident: item.sig().ident.clone(),
            self_type: impl_or_trait_info.map(|i| i.self_type.clone()),
            trait_instance: impl_or_trait_info.and_then(|i| i.trait_instance.cloned()),
            impl_or_trait_params: impl_or_trait_info.map(|i| i.params.clone()),
            params,
            knowns,
            is_test: item.attrs().iter().any(|a| a.path().is_ident("test")),
            is_track_caller: item
                .attrs()
                .iter()
                .any(|a| a.path().is_ident("track_caller")),
            implementation,
            has_receiver_argument: item.has_receiver_argument(),
            is_declared: true,
            declaration: None,
            fn_type,
            fn_scope_path: fn_scope_path.clone(),
            builtin: None,
        })))
    }

    // TODO: refactor
    pub fn new_from_struct_or_variant(
        ident: Ident,
        params: Parameters,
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
            self_type: None,
            trait_instance: None,
            impl_or_trait_params: None,
            knowns: params.bounds().clone().into_knowns(),
            params,
            is_test,
            is_track_caller: false,
            has_receiver_argument: false,
            is_declared: false,
            declaration: None,
            fn_type,
            fn_scope_path,
            builtin: None,
        }))
    }

    /// The function that drops a value of `type_`, given a pointer to it.
    ///
    /// The concrete type is baked into the definition rather than left as a generic
    /// parameter: `drop_in_place::<T>` is one function per `T` as far as execution is
    /// concerned, and a definition with no parameters is one that `call_function` can run
    /// without any of them being set.
    pub fn new_drop_code(type_: Type, span: &Span) -> Self {
        let fn_type = FnType::new(
            vec![Type::Pointer(PointerType::new(type_.clone(), true))],
            Type::UNIT,
        );
        Self(Arc::new(FunctionDefinitionInner {
            ident: Ident::new("drop_in_place", span.clone()),
            impl_or_trait_params: None,
            self_type: None,
            trait_instance: None,
            params: Parameters::empty(),
            knowns: Knowns::EMPTY,
            is_test: false,
            is_track_caller: false,
            implementation: FunctionImplementation::DropCode(type_),
            has_receiver_argument: false,
            is_declared: false,
            declaration: None,
            fn_type,
            fn_scope_path: DROP_IN_PLACE_SCOPE_PATH.clone(),
            builtin: None,
        }))
    }

    /// One of the `Fn`/`FnMut`/`FnOnce` methods of a closure.
    pub fn new_closure(
        closure_struct_type: &StructType,
        closure_kind: ClosureKind,
        spans: &ClosureSpans,
        arguments: Vec<Type>,
        return_type: Type,
        generics: EnclosingGenerics,
        definitions: Definitions<'_>,
    ) -> Result<Self> {
        let EnclosingGenerics { params, knowns } = generics;
        let trait_fn_ident = Ident::new(closure_kind.trait_fn_name(), spans.or1_token.span.clone());
        let trait_item = definitions
            .item_graph
            .trait_item(closure_kind.trait_path())?
            .clone();

        let receiver_type = match closure_kind {
            ClosureKind::Fn => Type::new_ref(closure_struct_type.clone().into()),
            ClosureKind::FnMut => Type::new_ref_mut(closure_struct_type.clone().into()),
            ClosureKind::FnOnce => closure_struct_type.clone().into(),
        };
        let fn_args = once(receiver_type)
            .chain(arguments.iter().cloned())
            .collect();
        // Add an extra path component to disambiguate implementations of different traits (Fn/FnMut/FnOnce).
        let fn_scope_path = closure_struct_type
            .struct_scope_path()
            .join(ScopePathComponent::Function(trait_fn_ident.clone()));

        Ok(Self(Arc::new(FunctionDefinitionInner {
            ident: trait_fn_ident,
            // Every parameter in scope is in `params`, so one mapping covers them and
            // `instantiation_mapping` has a single source. However, technically this
            // function should have trait params -- params of the corresponding `Fn*` trait.
            // TODO: set real trait params
            impl_or_trait_params: None,
            self_type: Some(closure_struct_type.clone().into()),
            trait_instance: Some(TraitInstance::new(
                trait_item,
                vec![Type::Tuple(TupleType::new(arguments)).into()],
            )),
            params,
            knowns,
            is_test: false,
            is_track_caller: false,
            implementation: FunctionImplementation::Closure(spans.full.clone()),
            has_receiver_argument: true,
            is_declared: false,
            declaration: None,
            fn_type: FnType::new(fn_args, return_type),
            fn_scope_path,
            builtin: None,
        })))
    }

    /// One of the `Fn`/`FnMut`/`FnOnce` methods of a function pointer.
    ///
    /// The receiver is the pointer, so the body of this function is a call of its own
    /// receiver -- see [`fn_pointer_redirect_fn`](crate::type_check::fn_pointer_redirect_fn),
    /// which builds it. `fn_scope_path` comes from the caller: a function pointer has no
    /// declaration of its own to take a path from, and the path is the key the body is
    /// cached under.
    pub fn new_fn_pointer_call(
        fn_type: &FnType,
        closure_kind: ClosureKind,
        fn_scope_path: ScopePath,
        span: &Span,
        definitions: Definitions<'_>,
    ) -> Result<Self> {
        let trait_fn_ident = Ident::new(closure_kind.trait_fn_name(), span.clone());
        let trait_item = definitions
            .item_graph
            .trait_item(closure_kind.trait_path())?
            .clone();
        let pointer_type = Type::Fn(fn_type.clone());
        let receiver_type = match closure_kind {
            ClosureKind::Fn => Type::new_ref(pointer_type.clone()),
            ClosureKind::FnMut => Type::new_ref_mut(pointer_type.clone()),
            ClosureKind::FnOnce => pointer_type.clone(),
        };
        let fn_args = once(receiver_type)
            .chain(fn_type.arguments().iter().cloned())
            .collect();

        Ok(Self(Arc::new(FunctionDefinitionInner {
            ident: trait_fn_ident,
            // TODO: fill in Fn* trait params.
            impl_or_trait_params: None,
            self_type: Some(pointer_type),
            trait_instance: Some(TraitInstance::new(
                trait_item,
                vec![Type::Tuple(TupleType::new(fn_type.arguments().to_vec())).into()],
            )),
            // The signature is concrete: a pointer only reaches this point once its type is
            // known, and the redirect is one function per signature.
            params: Parameters::empty(),
            knowns: Knowns::EMPTY,
            is_test: false,
            // A `#[track_caller]` target called through a pointer reports this redirect's
            // span rather than the user's call site. Fixing it means carrying the target's
            // flag here, which nothing needs yet.
            is_track_caller: false,
            implementation: FunctionImplementation::Closure(span.clone()),
            has_receiver_argument: true,
            is_declared: false,
            declaration: None,
            fn_type: FnType::new(fn_args, fn_type.return_type().clone()),
            fn_scope_path,
            builtin: None,
        })))
    }

    pub fn ident(&self) -> &Ident {
        &self.0.ident
    }

    pub fn is_test(&self) -> bool {
        self.0.is_test
    }

    pub fn is_track_caller(&self) -> bool {
        self.0.is_track_caller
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

    /// Type of `Self` in the function's parent trait or impl (if any).
    pub fn self_type(&self) -> Option<&Type> {
        self.0.self_type.as_ref()
    }

    /// The trait this function is an item of, where it is one.
    pub fn trait_instance(&self) -> Option<&TraitInstance> {
        self.0.trait_instance.as_ref()
    }

    pub fn params(&self) -> &Parameters {
        &self.0.params
    }

    /// What the function's body may assume: its own bounds and those of the items around it.
    pub fn knowns(&self) -> &Knowns {
        &self.0.knowns
    }

    /// The function as the source declares it: in terms of its own generic parameters,
    /// whatever they have been substituted with since, and with the lifetimes it is
    /// written with. Its signature is the only place to read the lifetimes of a signature
    /// from: what comes of putting values in place of parameters has none.
    ///
    /// `None` for a function the source does not declare, such as a closure or a
    /// constructor.
    pub fn declaration(&self) -> Option<&FunctionDefinition> {
        if !self.0.is_declared {
            return None;
        }
        Some(self.0.declaration.as_ref().unwrap_or(self))
    }

    pub fn impl_or_trait_params(&self) -> Option<&Parameters> {
        self.0.impl_or_trait_params.as_ref()
    }

    pub fn impl_or_trait_params_mut(&mut self) -> Option<&mut Parameters> {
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
        context: SubstitutionContext<'_>,
    ) -> Result<FunctionDefinition> {
        self.substitute_params_only(context)?
            .trait_default_to_concrete(context.definitions, context.error_level)
    }

    /// Apply the mapping without then looking up the implementation behind a trait item.
    ///
    /// Only [`Self::resolve_trait_item`] wants this: it has already decided which item
    /// runs, and going through [`Self::substitute_params`] to instantiate that item would
    /// make it decide again, forever.
    pub fn substitute_params_only(
        &self,
        context: SubstitutionContext<'_>,
    ) -> Result<FunctionDefinition> {
        if context.mapping.is_empty() {
            return Ok(self.clone());
        }
        // Substituting the parameters verifies the item's bounds, so it stays outside the cache:
        // a failure caused by the caller's knowns must not be stored under a key that omits them.
        let new_impl_or_trait_params = self
            .0
            .impl_or_trait_params
            .as_ref()
            .map(|params| params.substitute_params(context))
            .transpose()?;
        let params = self.0.params.substitute_params(context)?;
        // Only a function or closure identified by its scope path can use the cache.
        // Some synthetic functions cannot use the cache: every variant constructor of an enum carries
        // the enum's own path (`EnumVariantDefinition::as_function`), and every drop-code
        // function shares `DROP_IN_PLACE_SCOPE_PATH`. They have no body to substitute, so
        // they simply skip the cache.
        if !matches!(
            self.0.implementation,
            FunctionImplementation::Regular(_) | FunctionImplementation::Closure(_)
        ) {
            return self.substitute_params_inner(context, params, new_impl_or_trait_params);
        }
        let key = FunctionBodyInstantiation {
            fn_scope_path: self.0.fn_scope_path.clone(),
            params: params.values().to_vec(),
            impl_params: new_impl_or_trait_params
                .as_ref()
                .map(|params| params.values().to_vec())
                .unwrap_or_default(),
        };
        // The key is the same whatever lifetimes are written in the values, as types are
        // the same type whatever their lifetimes. So what is kept is made without them:
        // whoever names a function with lifetimes keeps those beside the definition, as
        // [`WrittenGenerics`].
        context.definitions.global_caches.functions.get_or_compute(
            &key,
            context.error_level,
            || {
                let mapping = context.mapping.without_regions();
                self.substitute_params_inner(
                    SubstitutionContext {
                        mapping: &mapping,
                        ..context
                    },
                    params.without_regions(),
                    new_impl_or_trait_params
                        .as_ref()
                        .map(Parameters::without_regions),
                )
            },
        )
    }

    /// The part of [`Self::substitute_params_only`] whose result the key covers.
    ///
    /// For a declared function, everything read here beyond the substituted parameters is a
    /// function of `fn_scope_path`, so two definitions sharing the key cannot differ. That
    /// includes `self_type` for a trait default method: `Self` is the trait's first parameter,
    /// so its value is in `impl_params`.
    fn substitute_params_inner(
        &self,
        context: SubstitutionContext<'_>,
        params: Parameters,
        new_impl_or_trait_params: Option<Parameters>,
    ) -> Result<FunctionDefinition> {
        let knowns = self.0.knowns.substitute_params(context)?;
        let context = context.with_knowns(&knowns);

        let mut inner = FunctionDefinitionInner {
            ident: self.0.ident.clone(),
            self_type: self
                .0
                .self_type
                .as_ref()
                .map(|params| params.substitute_params(context))
                .transpose()?,
            trait_instance: self
                .0
                .trait_instance
                .as_ref()
                .map(|params| params.substitute_params(context))
                .transpose()?,
            impl_or_trait_params: new_impl_or_trait_params,
            params,
            knowns: knowns.clone(),
            is_test: self.is_test(),
            is_track_caller: self.0.is_track_caller,
            implementation: self.0.implementation.substitute_params(context)?,
            has_receiver_argument: self.0.has_receiver_argument,
            is_declared: self.0.is_declared,
            declaration: self.declaration().cloned(),
            fn_type: self.0.fn_type.substitute_params(context)?,
            fn_scope_path: self.0.fn_scope_path.clone(),
            builtin: self.0.builtin.clone(),
        };
        inner.fn_type = untuple_fn_trait_arguments(
            inner.trait_instance.as_ref(),
            inner.fn_type,
            context.error_level,
        )?;

        let mut definition = Self(Arc::new(inner));
        builtins::override_function_substitution(&mut definition);
        Ok(definition)
    }

    /// If `self` is a trait default method, convert it to a concrete method from a
    /// matching trait implementation. Otherwise, return `self` unchanged.
    fn trait_default_to_concrete(
        self,
        context: Definitions<'_>,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        if !self.0.implementation.is_trait_default() {
            return Ok(self);
        }
        let (Some(self_type), Some(trait_instance)) = (&self.0.self_type, &self.0.trait_instance)
        else {
            return Ok(self);
        };
        // It's only important that the replacement happens before execution.
        // Technically we could replace it earlier when it's provided by a generic impl,
        // but attempting it too early can result in an error.
        if self_type.has_params() {
            return Ok(self);
        }
        // Which implementation a trait object's method runs is decided by its vtable, at the
        // call, so there is nothing to resolve here -- and no `impl Tr for dyn Tr` to find
        // if we asked.
        if self_type.is_dyn() {
            return Ok(self);
        }

        // Resolve built-in `Fn*` impl for a function pointer type.
        if let Some(fn_type) = self_type.as_fn()
            && let Some(kind) = ClosureKind::from_trait_path(trait_instance.trait_().trait_path())
        {
            return fn_pointer_redirect_fn(context, fn_type, kind, self.ident().span());
        }

        // Resolve built-in `Fn*` impl for a desugared closure type.
        if WELL_KNOWN
            .traits
            .all_fn_traits
            .contains(trait_instance.trait_().trait_path())
            && let Type::Struct(type_) = self_type
            && type_.is_closure()
        {
            let resolved_closures = context
                .package_caches(type_.struct_scope_path().package_id())?
                .resolved_closures
                .lock();
            let resolved_closure = resolved_closures
                .get(&ClosureType::new(type_.struct_scope_path().clone()))
                .context(error_level, "unresolved closure")?;
            let new_definition = if trait_instance.trait_().trait_path() == &WELL_KNOWN.traits.fn_ {
                resolved_closure.fn_.clone().ok_or_else(|| {
                    Error::new(
                        ErrorId::TraitBoundNotSatisfied,
                        self.ident().span(),
                        format!("expected a closure that implements `{}`, but provided closure only implements `{:?}`",
                            trait_instance,
                            resolved_closure.kind
                        ),
                        "trait bound not satisfied",
                        error_level,
                    )
                })?
            } else if trait_instance.trait_().trait_path() == &WELL_KNOWN.traits.fn_mut {
                resolved_closure.fn_mut.clone().ok_or_else(|| {
                    Error::new(
                        ErrorId::TraitBoundNotSatisfied,
                        self.ident().span(),
                        format!("expected a closure that implements `{}`, but provided closure only implements `{:?}`",
                            trait_instance,
                            resolved_closure.kind
                        ),
                        "trait bound not satisfied",
                        error_level,
                    )
                })?
            } else {
                // fn_once
                resolved_closure.fn_once.clone()
            };
            // The registry holds the closure in its generic form, so the instantiation the
            // struct type names has to be applied -- the same step the trait-impl path below
            // takes for a method of a generic impl. The guard above this one has already
            // established that the struct type carries no parameters of its own, so the
            // mapping is concrete.
            let mapping = resolved_closure
                .struct_definition
                .params()
                .create_mapping(type_.params())?;
            // Substitution reads the registry again, and this lock is not reentrant.
            drop(resolved_closures);
            return new_definition.substitute_params_only(SubstitutionContext::new(
                context,
                &mapping,
                &self.0.knowns,
                error_level,
            ));
        }

        // Asking for the impls rather than asserting a single impl: an argument of the trait may
        // still be open, and then more than one of them fits. For example,
        // `S::from(x)` is in that state
        // until the call site says whether it is `From<u32>` or `From<bool>`.
        // However, if there is only one candidate, it determines the trait's arguments.
        let candidates = context.trait_impls(
            self_type,
            TraitRequest::Instance(trait_instance),
            &self.0.knowns,
            error_level,
        )?;
        let trait_impl = match &candidates[..] {
            [trait_impl] => trait_impl,
            _ => {
                if trait_instance.has_type_params() {
                    // With the arguments still open or generic, more than one impl fitting is no
                    // conflict yet: a bound on a parameter is only decided once it is substituted.
                    return Ok(self);
                } else {
                    // Overlapping impls for a fully known instance: specialization, or a conflict.
                    most_specific_impl(
                        context,
                        &candidates,
                        self_type,
                        trait_instance,
                        &self.0.ident,
                        error_level,
                    )?
                }
            }
        };
        match trait_impl.item(&self.0.ident) {
            Ok(item) => {
                let replacement = item
                    .as_method()
                    .context(ErrorLevel::Detailed, "trait item is not a method")?
                    .as_function();
                // Replace `replacement`'s own (always unset) generic params with
                // `self`'s (possibly already set) generic params.
                let mapping =
                    map_fn_params_to_trait_fn_params(replacement, &self.0.params, error_level)?;
                replacement.substitute_params_only(SubstitutionContext::new(
                    context,
                    &mapping,
                    &self.0.knowns,
                    error_level,
                ))
            }
            // It doesn't, so the trait's own default is what runs.
            Err(_) => Ok(self),
        }
    }

    /// The body execution runs, instantiated for this call site.
    pub fn lowered_body(
        &self,
        context: Definitions<'_>,
        error_level: ErrorLevel,
    ) -> Result<Arc<execution::Body>> {
        let input = match &self.0.implementation {
            FunctionImplementation::Regular(input) => Some(input),
            // Closures are type checked along with the enclosing function/const, so
            // no input is needed. It's assumed to already exist in `function_bodies`.
            FunctionImplementation::Closure(_) => None,
            _ => {
                bail!(ErrorLevel::Detailed, "not a regular function");
            }
        };
        let impl_params = self.0.impl_or_trait_params.as_ref();
        if !self.0.params.has_set_params() && !impl_params.is_some_and(Parameters::has_set_params) {
            return self.generic_lowered_body(context, input, error_level);
        }
        let key = FunctionBodyInstantiation {
            fn_scope_path: self.0.fn_scope_path.clone(),
            params: self.0.params.values().to_vec(),
            impl_params: impl_params.map(|p| p.values().to_vec()).unwrap_or_default(),
        };
        context
            .global_caches
            .function_bodies
            .get_or_compute(&key, error_level, || {
                let body = self.generic_lowered_body(context, input, error_level)?;
                Ok(Arc::new(
                    body.substitute_params(SubstitutionContext::new(
                        context,
                        &self.instantiation_mapping(),
                        &self.0.knowns,
                        error_level,
                    ))
                    .or_err_span(self.0.ident.span())?,
                ))
            })
    }

    /// Lowering happens once per function; only the substitution is per call site.
    /// `input` should be present unless it's a closure.
    fn generic_lowered_body(
        &self,
        context: Definitions<'_>,
        input: Option<&FunctionAnalysisInput>,
        error_level: ErrorLevel,
    ) -> Result<Arc<execution::Body>> {
        let path = &self.0.fn_scope_path;
        context
            .package_caches(path.package_id())?
            .lowered_bodies
            .get_or_compute(
                path,
                || self.cyclic_body_error(path, error_level),
                || {
                    Ok(Arc::new(
                        self.generic_body(context, input, error_level)?
                            .lower(context)?,
                    ))
                },
            )
    }

    /// The analysed body before any type arguments are applied.
    /// `input` should be present unless it's a closure.
    fn generic_body(
        &self,
        context: Definitions<'_>,
        input: Option<&FunctionAnalysisInput>,
        error_level: ErrorLevel,
    ) -> Result<FunctionBody> {
        // Only the generic body is cached; each call site substitutes its own type
        // arguments into a clone of it.
        let path = &self.0.fn_scope_path;
        context
            .package_caches(path.package_id())?
            .function_bodies
            .get_or_compute(
                path,
                || self.cyclic_body_error(path, error_level),
                || {
                    let input = input.context(error_level, "missing closure in function_bodies")?;
                    FunctionBody::parse(context, input)
                },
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
    fn instantiation_mapping(&self) -> ParamMapping {
        let mut mapping = self.0.params.current_mapping();
        if let Some(impl_generics) = &self.0.impl_or_trait_params {
            mapping.add_from(impl_generics.current_mapping());
        }
        mapping
    }

    pub fn addr(&self) -> usize {
        Arc::as_ptr(&self.0).addr()
    }
}

#[derive(derive_more::Debug, Clone, Serialize, Deserialize)]
#[allow(clippy::large_enum_variant)]
pub enum FunctionImplementation {
    Regular(FunctionAnalysisInput),
    Closure(Span),
    VariantConstructor(EnumVariantDefinition),
    StructConstructor(StructDefinition),
    /// Drops a value of a concrete type: runs its `Drop` implementation if it has one,
    /// then drops each of its fields.
    DropCode(Type),
    Foreign(
        #[serde(with = "serde_rc")]
        #[debug(skip)]
        Arc<syn::ForeignItemFn>,
    ),
    /// A bodiless declaration of a compiler intrinsic: `fn abort() -> !;`.
    NoBody(
        #[serde(with = "serde_rc")]
        #[debug(skip)]
        Arc<syn::ItemFn>,
    ),
}

impl FunctionImplementation {
    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        match self {
            Self::Regular(input) => Ok(Self::Regular(input.clone())),
            Self::Closure(span) => Ok(Self::Closure(span.clone())),
            Self::VariantConstructor(definition) => Ok(Self::VariantConstructor(
                definition.substitute_params(context)?,
            )),
            Self::StructConstructor(definition) => Ok(Self::StructConstructor(
                definition.substitute_params(context)?,
            )),
            Self::DropCode(type_) => Ok(Self::DropCode(type_.substitute_params(context)?)),
            Self::Foreign(item) => Ok(Self::Foreign(item.clone())),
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
            // TODO: refine span
            FunctionImplementation::Closure(span) => Cow::Borrowed(span),
            FunctionImplementation::VariantConstructor(definition) => {
                Cow::Borrowed(definition.ident().span())
            }
            FunctionImplementation::StructConstructor(definition) => {
                if let Some(ident) = definition.ident() {
                    Cow::Borrowed(ident.span())
                } else {
                    warn!("return_type_span called on non-regular struct");
                    Cow::Owned(Span::call_site())
                }
            }
            FunctionImplementation::DropCode(_) => Cow::Owned(Span::call_site()),
            FunctionImplementation::Foreign(item) => match &item.sig.output {
                syn::ReturnType::Default => Cow::Borrowed(item.sig.ident.span()),
                syn::ReturnType::Type(_, type_) => type_.span(),
            },
            FunctionImplementation::NoBody(item) => match &item.sig.output {
                syn::ReturnType::Default => Cow::Borrowed(item.sig.ident.span()),
                syn::ReturnType::Type(_, type_) => type_.span(),
            },
        }
    }

    pub fn arguments_span(&self) -> Cow<'_, Span> {
        match self {
            FunctionImplementation::Regular(input) => input.arguments_span(),
            // TODO: refine span
            FunctionImplementation::Closure(span) => Cow::Borrowed(span),
            FunctionImplementation::VariantConstructor(definition) => {
                Cow::Borrowed(definition.ident().span())
            }
            FunctionImplementation::StructConstructor(definition) => {
                if let Some(ident) = definition.ident() {
                    Cow::Borrowed(ident.span())
                } else {
                    warn!("arguments_span called on non-regular struct");
                    Cow::Owned(Span::call_site())
                }
            }
            FunctionImplementation::DropCode(_) => Cow::Owned(Span::call_site()),
            FunctionImplementation::Foreign(item) => item.sig.inputs.span(),
            FunctionImplementation::NoBody(item) => item.sig.inputs.span(),
        }
    }
}

/// Map `from`'s own generic parameters to the corresponding `to`'s parameters.
///
/// A trait method and the impl method that provides it declare separate parameters, so the
/// two only correspond by position. That goes for the type and const parameters: the two can
/// name different lifetimes, as one of them can leave out a lifetime that the other names,
/// so nothing says which lifetime of `to` a lifetime parameter of `from` is.
fn map_fn_params_to_trait_fn_params(
    from: &FunctionDefinition,
    to: &Parameters,
    error_level: ErrorLevel,
) -> Result<ParamMapping> {
    let (lifetime_params, replacement_params): (Vec<_>, Vec<_>) = from
        .params()
        .params()
        .iter()
        .partition(|param| param.as_lifetime().is_some());
    let values: Vec<&ParameterValue> = to
        .pairs()
        .filter(|(param, _)| param.as_lifetime().is_none())
        .map(|(_, value)| value)
        .collect();
    ensure!(
        replacement_params.len() == values.len(),
        error_level,
        "trait item `{}` and its implementation declare a different number of parameters",
        from.ident(),
    );
    let mut mapping = ParamMapping::new();
    for param in lifetime_params {
        mapping.insert_param_mapping(param.clone(), ParameterValue::region(Region::Erased));
    }
    for (param, value) in replacement_params.into_iter().zip(values) {
        mapping.insert_param_mapping(param.clone(), value.clone());
    }
    Ok(mapping)
}

/// The type of a method's `self` argument: written out after `self:`, or the `Self` or
/// `&'a mut Self` that the shorthand `self` or `&'a mut self` stands for.
fn receiver_type(receiver: &syn::Receiver, error_level: ErrorLevel) -> Result<Cow<'_, syn::Type>> {
    let self_type = || {
        syn::Type::Path(syn::TypePath {
            attrs: Vec::new(),
            qself: None,
            path: Ident::new("Self", receiver.self_token.span.clone()).into(),
        })
    };
    Ok(match &receiver.kind {
        syn::ReceiverKind::Value => Cow::Owned(self_type()),
        syn::ReceiverKind::Reference(and_token, lifetime, mutability) => {
            Cow::Owned(syn::Type::Reference(syn::TypeReference {
                attrs: Vec::new(),
                and_token: and_token.clone(),
                lifetime: lifetime.clone(),
                mutability: mutability.clone(),
                elem: Box::new(self_type()),
            }))
        }
        syn::ReceiverKind::Typed(_colon, type_) => Cow::Borrowed(&**type_),
        _ => bail!(unsupported(receiver, "receiver", error_level)),
    })
}

/// Give a method of an `Fn*` trait the signature its caller sees.
///
/// `Fn::call` and its siblings are declared as taking the arguments as one tuple, `Args`,
/// but are called with the arguments spread out. Once `Args` is a known tuple, the declared
/// `fn(self, Args) -> R` is rewritten to `fn(self, A, B, ..) -> R`. A function that is not
/// an item of an `Fn*` trait, or whose `Args` is not known yet, keeps its type.
pub fn untuple_fn_trait_arguments(
    trait_instance: Option<&TraitInstance>,
    fn_type: FnType,
    error_level: ErrorLevel,
) -> Result<FnType> {
    let Some(trait_instance) = trait_instance else {
        return Ok(fn_type);
    };
    if !WELL_KNOWN
        .traits
        .all_fn_traits
        .contains(trait_instance.trait_().trait_path())
    {
        return Ok(fn_type);
    }
    let [ParameterValue::Type(arg)] = trait_instance.params() else {
        return Ok(fn_type);
    };
    if arg.is_parameter() || arg.is_unknown() {
        return Ok(fn_type);
    }
    let args = arg.as_tuple().with_context(error_level, || {
        format!("invalid trait instance `{trait_instance}`: expected tuple argument")
    })?;
    let self_arg = fn_type
        .arguments()
        .first()
        .context(error_level, "missing expected self arg")?
        .clone();
    Ok(FnType::new(
        once(self_arg)
            .chain(args.fields().iter().cloned())
            .collect(),
        fn_type.return_type().clone(),
    )
    .with_unsafe(fn_type.is_unsafe()))
}
