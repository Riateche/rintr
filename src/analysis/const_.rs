use {
    super::resolver::AnalysisInput,
    crate::{
        Error, ErrorLevel, Result, ScopePath,
        analysis::{
            LocalBindingIdent, StackFrameSizeInfo,
            expression::Expression,
            populate_stack_space,
            resolver::{FunctionOrConstBody, resolve_function_or_const},
        },
        bail,
        context::InterpreterContext,
        definitions::TypeParameters,
        execution::{ExecutionContext, ExpressionOutput, ExpressionOutput2},
        type_::Type,
    },
    derive_more::From,
    indexmap::IndexMap,
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
    std::{borrow::Cow, sync::Arc},
    syn::{Ident, spanned::Spanned},
};

/// A const body with every path resolved and every expression typed.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConstBody {
    locals: IndexMap<LocalBindingIdent, Type>,
    expression: Expression,
    #[serde(with = "serde_rc")]
    syn_repr: Arc<SynConst>,
    stack_frame_size_info: Result<StackFrameSizeInfo>,
}

impl ConstBody {
    pub fn new(
        locals: IndexMap<LocalBindingIdent, Type>,
        expression: Expression,
        syn_repr: Arc<SynConst>,
        stack_frame_size_info: Result<StackFrameSizeInfo>,
    ) -> Self {
        Self {
            locals,
            expression,
            syn_repr,
            stack_frame_size_info,
        }
    }

    /// Evaluate the body.
    pub fn execute(&self, context: &mut ExecutionContext<'_, '_>) -> Result<ExpressionOutput> {
        self.expression.execute(context)
    }

    /// Evaluate the body.
    pub fn execute2(&self, context: &mut ExecutionContext<'_, '_>) -> Result<ExpressionOutput2> {
        self.expression.execute2(context)
    }

    pub fn parse(context: &InterpreterContext, input: &ConstAnalysisInput) -> Result<ConstBody> {
        let output = resolve_function_or_const(
            context,
            &AnalysisInput {
                syn_repr: input.syn_repr.clone().into(),
                generics: TypeParameters::empty(),
                impl_or_trait_generics: input.impl_or_trait_generics.clone(),
                type_: input.type_.clone(),
                scope_path: input.parent_scope_path.clone(),
            },
        )?;
        let FunctionOrConstBody::Const(output) = output else {
            bail!(ErrorLevel::Detailed, "expected const");
        };
        Ok(output)
    }

    pub fn substitute_params(
        &self,
        context: &InterpreterContext,
        span: &Span,
        mapping: &IndexMap<Type, Type>,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        let mut new_locals = IndexMap::new();
        for (ident, type_) in &self.locals {
            new_locals.insert(
                ident.clone(),
                type_.substitute_params(context, span, mapping, error_level)?,
            );
        }
        let mut new_expression =
            self.expression
                .substitute_params(context, span, mapping, error_level)?;
        let stack_frame_size_info =
            populate_stack_space(context, &new_locals, &mut new_expression, error_level);
        Ok(Self {
            locals: new_locals,
            expression: new_expression,
            syn_repr: self.syn_repr.clone(),
            stack_frame_size_info,
        })
    }

    pub fn stack_frame_size_info(&self) -> Result<&StackFrameSizeInfo, Error> {
        self.stack_frame_size_info.as_ref().map_err(Clone::clone)
    }
}

#[derive(Debug, Clone, From, Serialize, Deserialize)]
pub enum SynConst {
    Regular(syn::ItemConst),
    Impl(syn::ImplItemConst),
    Trait(syn::TraitItemConst),
    /// Discriminant of an enum variant (`Variant = expr`). It is not a `const` item, but
    /// it is analyzed and evaluated exactly like one.
    Discriminant(syn::Variant),
}

impl SynConst {
    pub fn ident(&self) -> &Ident {
        match self {
            SynConst::Regular(item) => &item.ident,
            SynConst::Impl(item) => &item.ident,
            SynConst::Trait(item) => &item.ident,
            SynConst::Discriminant(item) => &item.ident,
        }
    }

    pub fn expr(&self) -> Option<&syn::Expr> {
        match self {
            SynConst::Regular(item) => Some(&item.expr),
            SynConst::Impl(item) => Some(&item.expr),
            SynConst::Trait(item) => item.default.as_ref().map(|(_eq, expr)| expr),
            SynConst::Discriminant(item) => item.discriminant.as_ref().map(|(_eq, expr)| expr),
        }
    }

    pub fn span(&self) -> Cow<'_, Span> {
        match self {
            SynConst::Regular(item) => item.span(),
            SynConst::Impl(item) => item.span(),
            SynConst::Trait(item) => item.span(),
            SynConst::Discriminant(item) => item.span(),
        }
    }
}

/// Everything the analysis of one const needs to know about it.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConstAnalysisInput {
    #[serde(with = "serde_rc")]
    syn_repr: Arc<SynConst>,
    impl_or_trait_generics: Option<TypeParameters>,
    type_: Type,
    parent_scope_path: ScopePath,
}

impl ConstAnalysisInput {
    pub fn new(
        syn_repr: Arc<SynConst>,
        impl_or_trait_generics: Option<TypeParameters>,
        type_: Type,
        parent_scope_path: ScopePath,
    ) -> Self {
        Self {
            syn_repr,
            impl_or_trait_generics,
            type_,
            parent_scope_path,
        }
    }
}
