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
pub struct BreakExpression {
    pub value: Option<Box<Expression>>,
    pub label: Option<syn::Lifetime>,
    pub span: Span,
}

impl BreakExpression {
    pub fn new(
        span: &Span,
        label: Option<&syn::Lifetime>,
        value: Option<&scoped::Expr>,
        context: &mut AnalysisContext<'_>,
    ) -> Result<Self> {
        Ok(Self {
            value: value
                .map(|expr| Expression::new(expr, context))
                .transpose()?
                .map(Box::new),
            label: label.cloned(),
            span: span.clone(),
        })
    }

    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        Ok(Self {
            value: self
                .value
                .as_ref()
                .map(|value| value.substitute_params(context))
                .transpose()?
                .map(Box::new),
            label: self.label.clone(),
            span: self.span.clone(),
        })
    }
}
