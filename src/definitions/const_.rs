//! `const` items.

use {
    crate::{
        ScopePath,
        analysis::{ConstAnalysisInput, ConstBody},
        bail,
        definitions::{TraitInstance, TypeParameters, trait_::instantiated_trait},
        error::{Context, Error, ErrorId, ErrorLevel, Result},
        executable,
        path_resolver::PathContext,
        scopes::Definitions,
        scopes::TraitRequest,
        type_::Type,
        type_inference::syn_type_to_type,
    },
    derivative::Derivative,
    indexmap::IndexMap,
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
    std::{
        hash::{Hash, Hasher},
        sync::Arc,
    },
    syn::Ident,
};

#[derive(Debug, Serialize, Deserialize)]
struct ConstItemInner {
    parent_scope_path: ScopePath,
    #[serde(with = "serde_rc")]
    item: Arc<syn::ItemConst>,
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
    pub fn new(parent_scope_path: ScopePath, item: Arc<syn::ItemConst>) -> Self {
        Self(Arc::new(ConstItemInner {
            parent_scope_path,
            item,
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
            .package_definitions(parent.package_id())?
            .consts
            .get_or_parse(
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
                || ConstDefinition::parse_non_impl(context, parent, &self.0.item, error_level),
            )
    }
}

#[derive(Derivative, Clone, Serialize, Deserialize)]
#[derivative(Debug)]
struct ConstDefinitionInner {
    parent_scope_path: ScopePath,
    ident: Ident,
    type_: Type,
    self_type: Option<Type>,
    impl_or_trait_params: Option<TypeParameters>,
    /// Whether this const is declared in a `trait` rather than an `impl`. A trait const
    /// is a placeholder until `Self` is known.
    is_trait_item: bool,
    #[serde(with = "serde_rc")]
    #[derivative(Debug = "ignore")]
    expr: Option<Arc<syn::Expr>>,
    body: Option<ConstAnalysisInput>,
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
    /// Parse a `const` item outside of an `impl`.
    pub fn parse_non_impl(
        context: Definitions<'_>,
        parent_scope_path: &ScopePath,
        item: &syn::ItemConst,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        let type_ = syn_type_to_type(
            context,
            parent_scope_path,
            &item.ty,
            PathContext::Regular,
            error_level,
        )?;
        let data = ConstDefinitionInner {
            parent_scope_path: parent_scope_path.clone(),
            ident: item.ident.clone(),
            self_type: None,
            impl_or_trait_params: None,
            is_trait_item: false,
            type_: type_.clone(),
            expr: Some(Arc::new((*item.expr).clone())),
            body: Some(ConstAnalysisInput::new(
                Arc::new(item.clone().into()),
                None,
                type_,
                parent_scope_path.clone(),
            )),
        };

        Ok(Self(Arc::new(data)))
    }

    /// Parse a `const` item inside an `impl`.
    pub fn parse_impl(
        context: Definitions<'_>,
        parent_scope_path: &ScopePath,
        self_type: &Type,
        impl_params: TypeParameters,
        item: &syn::ImplItemConst,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        let type_ = syn_type_to_type(
            context,
            parent_scope_path,
            &item.ty,
            PathContext::Regular,
            error_level,
        )?;
        let data = ConstDefinitionInner {
            parent_scope_path: parent_scope_path.clone(),
            ident: item.ident.clone(),
            self_type: Some(self_type.clone()),
            impl_or_trait_params: Some(impl_params.clone()),
            is_trait_item: false,
            type_: type_.clone(),
            expr: Some(Arc::new(item.expr.clone())),
            body: Some(ConstAnalysisInput::new(
                Arc::new(item.clone().into()),
                Some(impl_params),
                type_,
                parent_scope_path.clone(),
            )),
        };

        Ok(Self(Arc::new(data)))
    }

    /// Parse a `const` item inside a `trait`.
    /// Note: `self_type` is always the trait's `Self` parameter.
    pub fn parse_trait(
        context: Definitions<'_>,
        parent_scope_path: &ScopePath,
        self_type: &Type,
        trait_params: TypeParameters,
        item: &syn::TraitItemConst,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        let type_ = syn_type_to_type(
            context,
            parent_scope_path,
            &item.ty,
            PathContext::Regular,
            error_level,
        )?;
        let data = ConstDefinitionInner {
            parent_scope_path: parent_scope_path.clone(),
            ident: item.ident.clone(),
            self_type: Some(self_type.clone()),
            impl_or_trait_params: Some(trait_params.clone()),
            is_trait_item: true,
            type_: type_.clone(),
            expr: item
                .default
                .as_ref()
                .map(|(_eq, expr)| Arc::new(expr.clone())),
            body: if item.default.is_some() {
                Some(ConstAnalysisInput::new(
                    Arc::new(item.clone().into()),
                    Some(trait_params),
                    type_,
                    parent_scope_path.clone(),
                ))
            } else {
                None
            },
        };

        Ok(Self(Arc::new(data)))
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

    pub fn impl_or_trait_params(&self) -> Option<&TypeParameters> {
        self.0.impl_or_trait_params.as_ref()
    }

    pub fn impl_or_trait_params_mut(&mut self) -> Option<&mut TypeParameters> {
        Arc::make_mut(&mut self.0).impl_or_trait_params.as_mut()
    }

    pub fn substitute_params(
        &self,
        context: Definitions<'_>,
        span: &Span,
        mapping: &IndexMap<Type, Type>,
        known_impl: Option<&(Type, TraitInstance)>,
        error_level: ErrorLevel,
    ) -> Result<ConstDefinition> {
        Self(Arc::new(ConstDefinitionInner {
            impl_or_trait_params: if let Some(g) = &self.0.impl_or_trait_params {
                Some(g.substitute_params(context, span, mapping, known_impl, error_level)?)
            } else {
                None
            },
            parent_scope_path: self.0.parent_scope_path.clone(),
            ident: self.0.ident.clone(),
            type_: self
                .0
                .type_
                .substitute_params(context, span, mapping, error_level)?,
            self_type: self
                .0
                .self_type
                .as_ref()
                .map(|t| t.substitute_params(context, span, mapping, error_level))
                .transpose()?,
            is_trait_item: self.0.is_trait_item,
            expr: self.0.expr.clone(),
            body: self.0.body.clone(),
        }))
        .resolve_trait_item(context, span, known_impl, error_level)
    }

    /// Replace a trait const with the one its implementation provides, once `Self` is
    /// known. An implementation that doesn't override it keeps the trait's default.
    fn resolve_trait_item(
        self,
        context: Definitions<'_>,
        span: &Span,
        known_impl: Option<&(Type, TraitInstance)>,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        if !self.0.is_trait_item {
            return Ok(self);
        }
        if known_impl.is_some() {
            // We're already in a trait impl, so there is no need to substitute.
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
            Ok(item) => Ok(item
                .as_const()
                .context(ErrorLevel::Detailed, "trait item is not a const")?
                .clone()),
            Err(_) => Ok(self),
        }
    }

    // Superseded by the executable representation; removed with the rest of the old path.
    #[allow(dead_code)]
    pub fn analyzed_body(
        &self,
        context: Definitions<'_>,
        error_level: ErrorLevel,
    ) -> Result<ConstBody> {
        let body = self.generic_body(context, error_level)?;
        body.substitute_params(
            context,
            self.0.ident.span(),
            &self.instantiation_mapping(),
            error_level,
        )
    }

    /// The body evaluation runs, instantiated for this use site.
    pub fn lowered_body(
        &self,
        context: Definitions<'_>,
        error_level: ErrorLevel,
    ) -> Result<executable::Body> {
        let parent = &self.0.parent_scope_path;
        let ident = &self.0.ident;
        // Lowering happens once per const; only the substitution is per use site.
        let body = context
            .package_definitions(parent.package_id())?
            .lowered_const_bodies
            .get_or_parse(
                &(parent.clone(), ident.clone()),
                || self.cyclic_body_error(error_level),
                || self.generic_body(context, error_level)?.lower(),
            )?;
        body.substitute_params(
            context,
            self.0.ident.span(),
            &self.instantiation_mapping(),
            error_level,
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
            .package_definitions(parent.package_id())?
            .const_bodies
            .get_or_parse(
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

    /// The type arguments this use site supplies for the enclosing impl's parameters.
    fn instantiation_mapping(&self) -> IndexMap<Type, Type> {
        let mut mapping = IndexMap::new();
        if let Some(impl_generics) = &self.0.impl_or_trait_params {
            mapping.extend(
                impl_generics
                    .current_mapping()
                    .map(|(t, v)| (Type::GenericParameter(t), v)),
            );
        }
        mapping
    }
}
