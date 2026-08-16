//! `const` items.

use {
    crate::{
        ScopePath,
        analysis::{ConstAnalysisInput, ConstBody},
        bail,
        binding::BindingFrameKind,
        context::InterpreterContext,
        definitions::TypeParameters,
        error::{Context, ErrorLevel, Result},
        executor::{ExecutionContext, ExpressionOutput, execute_expression, syn_type_to_type},
        name_resolver::PathContext,
        type_::{Type, TypeHint},
        value::ValueBox,
    },
    derivative::Derivative,
    indexmap::IndexMap,
    parking_lot::Mutex,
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
    #[serde(with = "serde_rc")]
    definition: Arc<Mutex<Option<ConstDefinition>>>,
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
            definition: Arc::new(Mutex::new(None)),
        }))
    }

    pub fn ident(&self) -> &Ident {
        &self.0.item.ident
    }

    pub fn definition(
        &self,
        context: &InterpreterContext,
        error_level: ErrorLevel,
    ) -> Result<ConstDefinition> {
        let mut lock = self.0.definition.lock();
        if let Some(value) = &*lock {
            return Ok(value.clone());
        }
        let definition = ConstDefinition::parse_non_impl(
            context,
            &self.0.parent_scope_path,
            &self.0.item,
            error_level,
        )?;
        *lock = Some(definition.clone());
        Ok(definition)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConstBodySlot {
    input: ConstAnalysisInput,
    #[serde(with = "serde_rc")]
    body: Arc<Mutex<Option<ConstBody>>>,
}

#[derive(Derivative, Serialize, Deserialize)]
#[derivative(Debug)]
struct ConstDefinitionInner {
    parent_scope_path: ScopePath,
    ident: Ident,
    type_: Type,
    self_type: Option<Type>,
    impl_or_trait_params: Option<TypeParameters>,
    #[serde(with = "serde_rc")]
    #[derivative(Debug = "ignore")]
    expr: Option<Arc<syn::Expr>>,
    body: Option<ConstBodySlot>,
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
        context: &InterpreterContext,
        parent_scope_path: &ScopePath,
        item: &syn::ItemConst,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        let type_ = syn_type_to_type(
            context,
            parent_scope_path,
            &item.ty,
            PathContext::Declaration,
            error_level,
        )?;
        let data = ConstDefinitionInner {
            parent_scope_path: parent_scope_path.clone(),
            ident: item.ident.clone(),
            self_type: None,
            impl_or_trait_params: None,
            type_: type_.clone(),
            expr: Some(Arc::new((*item.expr).clone())),
            body: Some(ConstBodySlot {
                input: ConstAnalysisInput {
                    syn_repr: Arc::new(item.clone().into()),
                    impl_or_trait_generics: None,
                    type_,
                    parent_scope_path: parent_scope_path.clone(),
                },
                body: Arc::new(Mutex::new(None)),
            }),
        };

        Ok(Self(Arc::new(data)))
    }

    /// Parse a `const` item inside an `impl`.
    pub fn parse_impl(
        context: &InterpreterContext,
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
            PathContext::Declaration,
            error_level,
        )?;
        let data = ConstDefinitionInner {
            parent_scope_path: parent_scope_path.clone(),
            ident: item.ident.clone(),
            self_type: Some(self_type.clone()),
            impl_or_trait_params: Some(impl_params.clone()),
            type_: type_.clone(),
            expr: Some(Arc::new(item.expr.clone())),
            body: Some(ConstBodySlot {
                input: ConstAnalysisInput {
                    syn_repr: Arc::new(item.clone().into()),
                    impl_or_trait_generics: Some(impl_params),
                    type_,
                    parent_scope_path: parent_scope_path.clone(),
                },
                body: Arc::new(Mutex::new(None)),
            }),
        };

        Ok(Self(Arc::new(data)))
    }

    /// Parse a `const` item inside a `trait`.
    /// Note: `self_type` is always the trait's `Self` parameter.
    pub fn parse_trait(
        context: &InterpreterContext,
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
            PathContext::Declaration,
            error_level,
        )?;
        let data = ConstDefinitionInner {
            parent_scope_path: parent_scope_path.clone(),
            ident: item.ident.clone(),
            self_type: Some(self_type.clone()),
            impl_or_trait_params: Some(trait_params.clone()),
            type_: type_.clone(),
            expr: item
                .default
                .as_ref()
                .map(|(_eq, expr)| Arc::new(expr.clone())),
            body: if item.default.is_some() {
                Some(ConstBodySlot {
                    input: ConstAnalysisInput {
                        syn_repr: Arc::new(item.clone().into()),
                        impl_or_trait_generics: Some(trait_params),
                        type_,
                        parent_scope_path: parent_scope_path.clone(),
                    },
                    body: Arc::new(Mutex::new(None)),
                })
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

    pub fn substitute_params(
        &self,
        context: &InterpreterContext,
        span: &Span,
        mapping: &IndexMap<Type, Type>,
        error_level: ErrorLevel,
    ) -> Result<ConstDefinition> {
        Ok(Self(Arc::new(ConstDefinitionInner {
            impl_or_trait_params: if let Some(g) = &self.0.impl_or_trait_params {
                Some(g.substitute_params(context, span, mapping, error_level)?)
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
            expr: self.0.expr.clone(),
            body: self.0.body.clone(),
        })))
    }

    pub fn evaluate(
        &self,
        mut context: ExecutionContext<'_, '_>,
        span: &Span,
        error_level: ErrorLevel,
    ) -> Result<ValueBox> {
        let frame = context
            .binding_frames
            .push_frame(BindingFrameKind::Const, self.0.parent_scope_path.clone());

        if let Some(generics) = &self.0.impl_or_trait_params {
            generics.ensure_all_set(span, error_level)?;
            for (key, value) in generics.params().iter().zip(generics.values()) {
                frame.add_generic(key.clone(), value.clone());
            }
        }

        let expr = self
            .0
            .expr
            .as_ref()
            .context(error_level, "cannot evaluate const without default value")?;

        let _ = self.analyzed_body(context.interpreter, error_level)?;
        let value = execute_expression(
            context.reborrow(),
            &self.0.parent_scope_path,
            expr,
            &TypeHint::Exact(self.0.type_.clone()),
        );
        context.binding_frames.pop_frame()?;
        match value? {
            ExpressionOutput::Value(value) => Ok(value),
            ExpressionOutput::Break(request) => {
                Err(request.break_outside_loop_error(context.error_level))
            }
            ExpressionOutput::Continue(request) => {
                Err(request.continue_outside_loop_error(context.error_level))
            }
            ExpressionOutput::Return(request) => {
                Err(request.return_outside_fn_error(context.error_level))
            }
        }
    }

    pub fn analyzed_body(
        &self,
        context: &InterpreterContext,
        error_level: ErrorLevel,
    ) -> Result<ConstBody> {
        let Some(ConstBodySlot { input, body }) = &self.0.body else {
            bail!(
                ErrorLevel::Detailed,
                "cannot analyze trait const without default"
            );
        };

        let mut mapping = IndexMap::new();
        if let Some(impl_generics) = &self.0.impl_or_trait_params {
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
        let value = ConstBody::parse(context, input)?;

        let output = value.substitute_params(context, self.0.ident.span(), &mapping, error_level);
        *lock = Some(value);
        output
    }
}
