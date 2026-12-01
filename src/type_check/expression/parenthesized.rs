use {
    crate::{
        definitions::SubstitutionContext,
        error::Result,
        scoped,
        type_check::{context::AnalysisContext, expression::Expression},
    },
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
};

#[derive(derive_more::Debug, Clone, Serialize, Deserialize)]
pub struct ParenthesizedExpression {
    pub inner: Box<Expression>,
    pub span: Span,
}

impl ParenthesizedExpression {
    pub fn new(
        span: &Span,
        inner: &scoped::Expr,
        context: &mut AnalysisContext<'_>,
    ) -> Result<Self> {
        Ok(Self {
            inner: Box::new(Expression::new(inner, context)?),
            span: span.clone(),
        })
    }

    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        Ok(Self {
            inner: Box::new(self.inner.substitute_params(context)?),
            span: self.span.clone(),
        })
    }
}
