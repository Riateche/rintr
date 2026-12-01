use {
    crate::{
        definitions::SubstitutionContext,
        error::Result,
        operators::is_compound_assign,
        scoped,
        type_check::{context::AnalysisContext, expression::Expression},
    },
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
};

// Temporary representation, should be promoted to `CallExpression`.
#[derive(derive_more::Debug, Clone, Serialize, Deserialize)]
pub struct BinaryExpression {
    pub left: Box<Expression>,
    pub right: Box<Expression>,
    pub op: syn::BinOp,
    pub span: Span,
}

impl BinaryExpression {
    pub fn new(
        span: &Span,
        op: &syn::BinOp,
        left: &scoped::Expr,
        right: &scoped::Expr,
        context: &mut AnalysisContext<'_>,
    ) -> Result<Self> {
        let mut left = Expression::new(left, context)?;
        if is_compound_assign(op) {
            // `x += 1` writes through `x`, so -- as with `x = 1` -- that is what makes it a
            // mutable place. Only the operators that assign mark it: `x + 1` reads `x`.
            left.mark_mutable_place();
        }
        Ok(Self {
            left: Box::new(left),
            right: Box::new(Expression::new(right, context)?),
            op: op.clone(),
            span: span.clone(),
        })
    }

    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        Ok(Self {
            left: Box::new(self.left.substitute_params(context)?),
            right: Box::new(self.right.substitute_params(context)?),
            op: self.op.clone(),
            span: self.span.clone(),
        })
    }
}
