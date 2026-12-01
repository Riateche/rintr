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
pub struct ArrayExpression {
    pub elements: Vec<Expression>,
    pub span: Span,
}

impl ArrayExpression {
    pub fn new(
        span: &Span,
        elements: &[scoped::Expr],
        context: &mut AnalysisContext<'_>,
    ) -> Result<Self> {
        Ok(Self {
            elements: elements
                .iter()
                .map(|element| Expression::new(element, context))
                .collect::<Result<_>>()?,
            span: span.clone(),
        })
    }

    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        Ok(Self {
            elements: self
                .elements
                .iter()
                .map(|element| element.substitute_params(context))
                .collect::<Result<Vec<_>>>()?,
            span: self.span.clone(),
        })
    }
}
