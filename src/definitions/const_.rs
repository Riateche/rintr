//! `const` items.

use {
    crate::{
        ScopePath, bail,
        definitions::{
            Elision, ImplOrTraitInfo, Knowns, ParamMapping, Parameters, SubstitutionContext,
            TraitInstance,
        },
        error::{Context, Error, ErrorId, ErrorLevel, Result, WithErrSpan},
        execution,
        global_caches::ConstBodyInstantiation,
        packages::{Definitions, TraitRequest},
        path_resolver::PathContext,
        scoped,
        type_::{Type, TypeParseContext, syn_type_to_type},
        type_check::{ConstAnalysisInput, ConstBody},
    },
    serde::{Deserialize, Serialize},
    std::{
        hash::{Hash, Hasher},
        sync::{Arc, OnceLock},
    },
    syn::Ident,
};

#[derive(derive_more::Debug, Serialize, Deserialize)]
struct ConstItemInner {
    parent_scope_path: ScopePath,
    #[serde(with = "serde_rc")]
    #[debug(skip)]
    item: Arc<syn::ItemConst>,
    /// The initializer, as built by scope initialization.
    #[serde(with = "serde_rc")]
    body: Arc<scoped::Expr>,
}

/// Type namespace item corresponding to a `const`.
///
/// Note that `ConstItem` only represents free-standing consts,
/// not consts in traits and impls. This is an important distinction
/// because only free-standing consts can be imported.
///
/// `ConstItem` is created and registered during scope initialization phase.
/// It can be used later at execution stage to obtain a `ConstDefinition`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConstItem(#[serde(with = "serde_rc")] Arc<ConstItemInner>);

impl PartialEq for ConstItem {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl ConstItem {
    pub fn new(
        parent_scope_path: ScopePath,
        item: Arc<syn::ItemConst>,
        body: scoped::Expr,
    ) -> Self {
        Self(Arc::new(ConstItemInner {
            parent_scope_path,
            item,
            body: Arc::new(body),
        }))
    }

    pub fn ident(&self) -> &Ident {
        &self.0.item.ident
    }

    pub fn definition(
        &self,
        context: Definitions<'_>,
        error_level: ErrorLevel,
    ) -> Result<ConstDefinition> {
        let parent = &self.0.parent_scope_path;
        let ident = &self.0.item.ident;
        context
            .package_caches(parent.package_id())?
            .consts
            .get_or_compute(
                &(parent.clone(), ident.clone()),
                || {
                    Error::new(
                        ErrorId::CyclicDefinition,
                        ident,
                        format!(
                            "cannot resolve const `{parent}::{ident}` because it depends on itself"
                        ),
                        "cyclic definition",
                        error_level,
                    )
                },
                || {
                    ConstDefinition::parse_free_standing(
                        context,
                        parent,
                        &self.0.item,
                        self.0.body.clone(),
                        error_level,
                    )
                },
            )
    }
}

#[derive(derive_more::Debug, Clone, Serialize, Deserialize)]
struct ConstDefinitionInner {
    parent_scope_path: ScopePath,
    ident: Ident,
    type_: Type,
    self_type: Option<Type>,
    trait_instance: Option<TraitInstance>,
    impl_or_trait_params: Option<Parameters>,
    // Knowns of the outer trait or impl (if any).
    knowns: Knowns,
    /// Whether this const is declared in a `trait` rather than an `impl`. A trait const
    /// is a placeholder until `Self` is known.
    is_trait_item: bool,
    #[serde(with = "serde_rc")]
    #[debug(skip)]
    expr: Option<Arc<syn::Expr>>,
    body: Option<ConstAnalysisInput>,
    /// Set for a const lowering made up, which has no item to be analysed from.
    generated: Option<GeneratedConst>,
}

/// What a const made up by lowering has in place of an item: see
/// [`ConstDefinition::generated`].
#[derive(Debug, Clone, Serialize, Deserialize)]
struct GeneratedConst {
    /// The body, which is an expression of the body the const was made up in and was
    /// analysed with it.
    #[serde(with = "serde_rc")]
    body: Arc<ConstBody>,
    /// `body` lowered, once it has been. Every instantiation of the const shares it.
    ///
    /// Kept here rather than in the cache of lowered const bodies, which finds a body by
    /// the name of its const: a generated const has no name of its own.
    #[serde(skip)]
    lowered: Arc<OnceLock<Arc<execution::Body>>>,
    /// Everything substituted into the const so far.
    ///
    /// The const can name any generic parameter the body around it can -- a function's as
    /// well as an impl's -- and has no list of them to hold the values in. It is
    /// instantiated together with that body, by the same mappings, so those are what is
    /// kept.
    mapping: ParamMapping,
}

/// `const` item with resolved types.
///
/// `ConstDefinition` represents any kind of consts, both
/// free-standing and within impls or traits.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConstDefinition(#[serde(with = "serde_rc")] Arc<ConstDefinitionInner>);

impl PartialEq for ConstDefinition {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}
impl Eq for ConstDefinition {}
impl Hash for ConstDefinition {
    fn hash<H: Hasher>(&self, state: &mut H) {
        Arc::as_ptr(&self.0).hash(state);
    }
}

impl ConstDefinition {
    /// Parse a `const` item outside of an `impl` or `trait`.
    pub fn parse_free_standing(
        context: Definitions<'_>,
        parent_scope_path: &ScopePath,
        item: &syn::ItemConst,
        body: Arc<scoped::Expr>,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        // A lifetime that the type leaves out is `'static`.
        let mut elision = Elision::for_static();
        let type_ = syn_type_to_type(
            context,
            parent_scope_path,
            &item.ty,
            PathContext::Regular,
            // A free-standing `const` has no generics and lives in module scope.
            &Knowns::EMPTY,
            &mut TypeParseContext::with_elision(&mut elision),
            error_level,
        )?;
        let data = ConstDefinitionInner {
            parent_scope_path: parent_scope_path.clone(),
            ident: item.ident.clone(),
            self_type: None,
            trait_instance: None,
            impl_or_trait_params: None,
            knowns: Knowns::empty(),
            is_trait_item: false,
            type_: type_.clone(),
            expr: Some(Arc::new((*item.expr).clone())),
            body: Some(ConstAnalysisInput::new(
                Arc::new(item.clone()).into(),
                body,
                None,
                Knowns::empty(),
                type_,
                parent_scope_path.clone(),
            )),
            generated: None,
        };

        Ok(Self(Arc::new(data)))
    }

    /// Parse a `const` item inside an `impl`.
    pub fn parse_in_impl(
        context: Definitions<'_>,
        parent_scope_path: &ScopePath,
        impl_info: &ImplOrTraitInfo,
        item: &syn::ImplItemConst,
        body: Arc<scoped::Expr>,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        // A lifetime that the type leaves out is `'static`.
        let mut elision = Elision::for_static();
        let type_ = syn_type_to_type(
            context,
            parent_scope_path,
            &item.ty,
            PathContext::Regular,
            impl_info.knowns,
            &mut TypeParseContext::with_elision(&mut elision),
            error_level,
        )?;
        let data = ConstDefinitionInner {
            parent_scope_path: parent_scope_path.clone(),
            ident: item.ident.clone(),
            self_type: Some(impl_info.self_type.clone()),
            trait_instance: impl_info.trait_instance.cloned(),
            impl_or_trait_params: Some(impl_info.params.clone()),
            // Consts cannot have generics of their own, so all knowns are from the parent block.
            knowns: impl_info.knowns.clone(),
            is_trait_item: false,
            type_: type_.clone(),
            expr: Some(Arc::new(item.expr.clone())),
            // TODO: remove duplicated fields from input
            body: Some(ConstAnalysisInput::new(
                Arc::new(item.clone()).into(),
                body,
                Some(impl_info.params.clone()),
                impl_info.knowns.clone(),
                type_,
                parent_scope_path.clone(),
            )),
            generated: None,
        };

        Ok(Self(Arc::new(data)))
    }

    /// Parse a `const` item inside a `trait`.
    /// Note: `self_type` is always the trait's `Self` parameter.
    pub fn parse_in_trait(
        context: Definitions<'_>,
        parent_scope_path: &ScopePath,
        trait_info: &ImplOrTraitInfo,
        item: &syn::TraitItemConst,
        body: Option<Arc<scoped::Expr>>,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        // A lifetime that the type leaves out is `'static`.
        let mut elision = Elision::for_static();
        let type_ = syn_type_to_type(
            context,
            parent_scope_path,
            &item.ty,
            PathContext::Regular,
            trait_info.knowns,
            &mut TypeParseContext::with_elision(&mut elision),
            error_level,
        )?;
        let data = ConstDefinitionInner {
            parent_scope_path: parent_scope_path.clone(),
            ident: item.ident.clone(),
            self_type: Some(trait_info.self_type.clone()),
            trait_instance: trait_info.trait_instance.cloned(),
            impl_or_trait_params: Some(trait_info.params.clone()),
            // Consts cannot have generics of their own, so all bounds and knowns are from the parent block.
            knowns: trait_info.knowns.clone(),
            is_trait_item: true,
            type_: type_.clone(),
            expr: item
                .default
                .as_ref()
                .map(|(_eq, expr)| Arc::new(expr.clone())),
            // TODO: avoid duplicating data in analysis input, but make sure the input is not substituted
            body: body.map(|body| {
                ConstAnalysisInput::new(
                    Arc::new(item.clone()).into(),
                    body,
                    Some(trait_info.params.clone()),
                    trait_info.knowns.clone(),
                    type_,
                    parent_scope_path.clone(),
                )
            }),
            generated: None,
        };

        Ok(Self(Arc::new(data)))
    }

    /// A const for the value of `body`, which is an expression of some other body: one
    /// that has to stay where it is for the rest of the program, unlike a temporary.
    ///
    /// It is evaluated like any other const, once for each set of generic arguments, and
    /// the memory its value is in is what the expression is from then on.
    ///
    /// `index` numbers the consts made up for one body. It is only for display: nothing
    /// finds a generated const by name, and two of them can have the same one.
    pub fn generated(type_: Type, knowns: Knowns, body: ConstBody, index: u64) -> Self {
        let ident = Ident::new(
            &format!("_promoted{index}"),
            body.syn_repr().primary_span().into_owned(),
        );
        Self(Arc::new(ConstDefinitionInner {
            parent_scope_path: body.scope_path().clone(),
            ident,
            type_,
            self_type: None,
            trait_instance: None,
            impl_or_trait_params: None,
            knowns,
            is_trait_item: false,
            expr: None,
            body: None,
            generated: Some(GeneratedConst {
                body: Arc::new(body),
                lowered: Arc::default(),
                mapping: ParamMapping::new(),
            }),
        }))
    }

    /// Whether lowering made this const up: see [`Self::generated`].
    pub fn is_generated(&self) -> bool {
        self.0.generated.is_some()
    }

    pub fn ident(&self) -> &Ident {
        &self.0.ident
    }

    pub fn type_(&self) -> &Type {
        &self.0.type_
    }

    pub fn self_type(&self) -> Option<&Type> {
        self.0.self_type.as_ref()
    }

    pub fn impl_or_trait_params(&self) -> Option<&Parameters> {
        self.0.impl_or_trait_params.as_ref()
    }

    pub fn impl_or_trait_params_mut(&mut self) -> Option<&mut Parameters> {
        Arc::make_mut(&mut self.0).impl_or_trait_params.as_mut()
    }

    pub fn knowns(&self) -> &Knowns {
        &self.0.knowns
    }

    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<ConstDefinition> {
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
    ) -> Result<ConstDefinition> {
        if let Some(generated) = &self.0.generated {
            return self.substitute_generated(generated, context);
        }
        // Substituting the parameters verifies the item's bounds, so it stays outside the cache:
        // a failure caused by the caller's knowns must not be stored under a key that omits them.
        let impl_or_trait_params = self
            .0
            .impl_or_trait_params
            .as_ref()
            .map(|t| t.substitute_params(context))
            .transpose()?
            // What is kept is the same whatever lifetimes the values are written with.
            .map(|params| params.without_regions());
        let key = ConstBodyInstantiation {
            parent_scope_path: self.0.parent_scope_path.clone(),
            ident: self.0.ident.clone(),
            impl_params: impl_or_trait_params
                .as_ref()
                .map(|params| params.values().to_vec())
                .unwrap_or_default(),
        };
        context
            .definitions
            .global_caches
            .consts
            .get_or_compute(&key, context.error_level, || {
                self.substitute_params_inner(context, impl_or_trait_params)
            })
    }

    /// The part of [`Self::substitute_params_only`] whose result the key covers.
    ///
    /// A const has no parameters of its own, and everything read here beyond the impl's
    /// parameters is a function of the parent scope path and ident. For a trait const that
    /// includes `self_type`: `Self` is the trait's first parameter, so its value is in
    /// `impl_params`.
    fn substitute_params_inner(
        &self,
        context: SubstitutionContext<'_>,
        impl_or_trait_params: Option<Parameters>,
    ) -> Result<ConstDefinition> {
        let knowns = self.0.knowns.substitute_params(context)?;
        let context = context.with_knowns(&knowns);

        Ok(Self(Arc::new(ConstDefinitionInner {
            impl_or_trait_params,
            knowns: knowns.clone(),
            parent_scope_path: self.0.parent_scope_path.clone(),
            ident: self.0.ident.clone(),
            type_: self.0.type_.substitute_params(context)?,
            self_type: self
                .0
                .self_type
                .as_ref()
                .map(|t| t.substitute_params(context))
                .transpose()?,
            trait_instance: self
                .0
                .trait_instance
                .as_ref()
                .map(|t| t.substitute_params(context))
                .transpose()?,
            is_trait_item: self.0.is_trait_item,
            expr: self.0.expr.clone(),
            body: self.0.body.clone(),
            generated: None,
        })))
    }

    /// [`Self::substitute_params_only`] for a const made up by lowering.
    ///
    /// Not cached: the one use of such a const is the statement it was made up for, so it
    /// is instantiated as often as the body that statement is in, which is cached itself.
    fn substitute_generated(
        &self,
        generated: &GeneratedConst,
        context: SubstitutionContext<'_>,
    ) -> Result<ConstDefinition> {
        if context.mapping.is_empty() {
            return Ok(self.clone());
        }
        let knowns = self.0.knowns.substitute_params(context)?;
        let context = context.with_knowns(&knowns);
        Ok(Self(Arc::new(ConstDefinitionInner {
            type_: self.0.type_.substitute_params(context)?,
            generated: Some(GeneratedConst {
                body: generated.body.clone(),
                lowered: generated.lowered.clone(),
                mapping: generated.mapping.then(context)?,
            }),
            knowns: knowns.clone(),
            ..(*self.0).clone()
        })))
    }

    /// Replace a trait const with the one its implementation provides, once `Self` is
    /// known. An implementation that doesn't override it keeps the trait's default.
    fn trait_default_to_concrete(
        self,
        context: Definitions<'_>,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        if !self.0.is_trait_item {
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
        let trait_impl = context.trait_impl(
            self_type,
            TraitRequest::Instance(trait_instance),
            &self.0.knowns,
            error_level,
        )?;
        match trait_impl.item(&self.0.ident) {
            // Unlike `FunctionDefinition::trait_default_to_concrete`, no further substitution
            // is needed here because consts cannot have their own generics.
            Ok(item) => Ok(item
                .as_const()
                .context(ErrorLevel::Detailed, "trait item is not a const")?
                .clone()),
            Err(_) => Ok(self),
        }
    }

    /// The body evaluation runs, instantiated for this use site.
    pub fn lowered_body(
        &self,
        context: Definitions<'_>,
        error_level: ErrorLevel,
    ) -> Result<Arc<execution::Body>> {
        if let Some(generated) = &self.0.generated {
            let body = match generated.lowered.get() {
                Some(body) => body.clone(),
                None => {
                    let body = Arc::new(generated.body.lower(context)?);
                    generated.lowered.get_or_init(|| body).clone()
                }
            };
            if generated.mapping.is_empty() {
                return Ok(body);
            }
            // Not cached, for the reason `substitute_generated` is not.
            return Ok(Arc::new(
                body.substitute_params(SubstitutionContext::new(
                    context,
                    &generated.mapping,
                    self.knowns(),
                    error_level,
                ))
                .or_err_span(self.0.ident.span())?,
            ));
        }
        let impl_params = self.0.impl_or_trait_params.as_ref();
        if !impl_params.is_some_and(Parameters::has_set_params) {
            return self.generic_lowered_body(context, error_level);
        }
        let key = ConstBodyInstantiation {
            parent_scope_path: self.0.parent_scope_path.clone(),
            ident: self.0.ident.clone(),
            impl_params: impl_params.map(|p| p.values().to_vec()).unwrap_or_default(),
        };
        context
            .global_caches
            .const_bodies
            .get_or_compute(&key, error_level, || {
                let body = self.generic_lowered_body(context, error_level)?;
                Ok(Arc::new(
                    body.substitute_params(SubstitutionContext::new(
                        context,
                        &self.impl_or_trait_param_mapping(),
                        self.knowns(),
                        error_level,
                    ))
                    .or_err_span(self.0.ident.span())?,
                ))
            })
    }

    /// Lowering happens once per const; only the substitution is per use site.
    fn generic_lowered_body(
        &self,
        context: Definitions<'_>,
        error_level: ErrorLevel,
    ) -> Result<Arc<execution::Body>> {
        let parent = &self.0.parent_scope_path;
        let ident = &self.0.ident;
        context
            .package_caches(parent.package_id())?
            .lowered_const_bodies
            .get_or_compute(
                &(parent.clone(), ident.clone()),
                || self.cyclic_body_error(error_level),
                || {
                    Ok(Arc::new(
                        self.generic_body(context, error_level)?.lower(context)?,
                    ))
                },
            )
    }

    /// The analysed body before any type arguments are applied.
    fn generic_body(&self, context: Definitions<'_>, error_level: ErrorLevel) -> Result<ConstBody> {
        let Some(input) = &self.0.body else {
            bail!(
                ErrorLevel::Detailed,
                "cannot analyze trait const without default"
            );
        };
        // Only the generic body is cached; each use substitutes its own type arguments
        // into a clone of it.
        let parent = &self.0.parent_scope_path;
        let ident = &self.0.ident;
        context
            .package_caches(parent.package_id())?
            .const_bodies
            .get_or_compute(
                &(parent.clone(), ident.clone()),
                || self.cyclic_body_error(error_level),
                || ConstBody::parse(context, input),
            )
    }

    fn cyclic_body_error(&self, error_level: ErrorLevel) -> Error {
        let parent = &self.0.parent_scope_path;
        let ident = &self.0.ident;
        Error::new(
            ErrorId::CyclicDefinition,
            ident,
            format!(
                "cannot analyze body of const `{parent}::{ident}` \
                 because it depends on itself"
            ),
            "cyclic definition",
            error_level,
        )
    }

    /// Values of the generic arguments of the enclosing impl or trait.
    fn impl_or_trait_param_mapping(&self) -> ParamMapping {
        let mut mapping = ParamMapping::new();
        if let Some(impl_or_trait_params) = &self.0.impl_or_trait_params {
            mapping.add_from(impl_or_trait_params.current_mapping());
        }
        mapping
    }
}
