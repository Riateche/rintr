use {
    crate::{
        analysis::{Literal, function::FunctionAnalysisContext},
        error::Result,
        type_::Type,
    },
    syn::spanned::Spanned,
};

#[derive(Debug, Clone)]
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
}
