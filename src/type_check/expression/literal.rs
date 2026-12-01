use {
    crate::{
        definitions::SubstitutionContext,
        error::Result,
        type_check::{context::AnalysisContext, literal::Literal},
    },
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
};

#[derive(derive_more::Debug, Clone, Serialize, Deserialize)]
pub struct LiteralExpression {
    pub literal: Literal,
    pub span: Span,
}

impl LiteralExpression {
    pub fn new(span: &Span, lit: &syn::Lit, context: &mut AnalysisContext<'_>) -> Result<Self> {
        Ok(Self {
            literal: Literal::new(lit.clone(), context)?,
            span: span.clone(),
        })
    }

    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        Ok(Self {
            literal: self.literal.substitute_params(context)?,
            span: self.span.clone(),
        })
    }
}
