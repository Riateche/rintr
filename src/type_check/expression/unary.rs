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

// Trait-backed unary operations will be promoted from `UnaryExpression` to `CallExpression`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UnaryExpression {
    pub base: Box<Expression>,
    /// Whether this deref is written through, so it needs `DerefMut` rather than `Deref`.
    ///
    /// Only meaningful for `*`. Decided by where the expression sits rather than by any
    /// type, so it is set once at construction by whoever owns the place -- see
    /// [`Expression::mark_mutable_place`].
    pub is_mutable_place: bool,
    pub op: syn::UnOp,
    pub span: Span,
}

impl UnaryExpression {
    pub fn new(
        span: &Span,
        op: &syn::UnOp,
        base: &scoped::Expr,
        context: &mut AnalysisContext<'_>,
    ) -> Result<Self> {
        Ok(Self {
            base: Box::new(Expression::new(base, context)?),
            is_mutable_place: false,
            op: op.clone(),
            span: span.clone(),
        })
    }

    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        Ok(Self {
            base: Box::new(self.base.substitute_params(context)?),
            is_mutable_place: self.is_mutable_place,
            op: self.op.clone(),
            span: self.span.clone(),
        })
    }
}
