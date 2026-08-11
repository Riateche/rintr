use {
    crate::{
        analysis::{function::FunctionAnalysisContext, pattern::Pattern},
        error::Result,
        type_::Type,
    },
    syn::spanned::Spanned,
};

#[derive(Debug, Clone)]
pub struct ParenthesizedPattern {
    pub inner: Box<Pattern>,
    pub syn_repr: syn::PatParen,
}

impl ParenthesizedPattern {
    pub fn new(syn_repr: syn::PatParen, context: &mut FunctionAnalysisContext<'_>) -> Result<Self> {
        Ok(Self {
            inner: Box::new(Pattern::new((*syn_repr.pat).clone(), context)?),
            syn_repr,
        })
    }

    pub fn resolve(
        &mut self,
        context: &mut FunctionAnalysisContext<'_>,
        self_type: &Type,
    ) -> Result<()> {
        self.inner.resolve(context)?;
        context.equalize_types(&self.inner.type_, &self.syn_repr.span(), self_type, None)
    }
}
