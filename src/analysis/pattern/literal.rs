use {
    crate::{
        analysis::{Literal, function::FunctionAnalysisContext},
        context::InterpreterContext,
        error::{ErrorLevel, Result},
        type_::Type,
    },
    indexmap::IndexMap,
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
    syn::spanned::Spanned,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LiteralPattern {
    pub literal: Literal,
    pub syn_repr: syn::PatLit,
}

impl LiteralPattern {
    pub fn new(syn_repr: syn::PatLit, context: &mut FunctionAnalysisContext<'_>) -> Result<Self> {
        Ok(Self {
            literal: Literal::new(syn_repr.lit.clone(), context)?,
            syn_repr,
        })
    }

    pub fn resolve(
        &mut self,
        context: &mut FunctionAnalysisContext<'_>,
        self_type: &Type,
    ) -> Result<()> {
        self.literal.type_ = self.literal.type_.substitute_params(
            context.interpreter,
            &self.syn_repr.span(),
            context.current_type_substitutions,
            context.error_level,
        )?;
        // TODO: validate type after substitution
        context.equalize_types(&self.literal.type_, &self.syn_repr.span(), self_type, None)
    }

    pub fn substitute_params(
        &self,
        context: &InterpreterContext,
        span: &Span,
        mapping: &IndexMap<Type, Type>,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        Ok(Self {
            literal: self
                .literal
                .substitute_params(context, span, mapping, error_level)?,
            syn_repr: self.syn_repr.clone(),
        })
    }
}
