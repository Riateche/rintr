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

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AssignExpression {
    pub left: Box<Expression>,
    pub right: Box<Expression>,
    pub span: Span,
}

impl AssignExpression {
    pub fn new(
        span: &Span,
        left: &scoped::Expr,
        right: &scoped::Expr,
        context: &mut AnalysisContext<'_>,
    ) -> Result<Self> {
        let mut left = Expression::new(left, context)?;
        // Assigning to it is what makes it a mutable place.
        left.mark_mutable_place();
        Ok(Self {
            left: Box::new(left),
            right: Box::new(Expression::new(right, context)?),
            span: span.clone(),
        })
    }

    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        Ok(Self {
            left: Box::new(self.left.substitute_params(context)?),
            right: Box::new(self.right.substitute_params(context)?),
            span: self.span.clone(),
        })
    }
}
