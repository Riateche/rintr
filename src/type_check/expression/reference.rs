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
pub struct ReferenceExpression {
    pub base: Box<Expression>,
    pub is_mutable: bool,
    /// `&raw const base` or `&raw mut base`: the same address, typed as a raw pointer.
    pub is_raw: bool,
    /// A `&mut` that only reserves `base` until the reference is first used: see
    /// [`BorrowKind::Mut`](crate::execution::BorrowKind::Mut). Never set for a borrow the
    /// source spells out.
    pub is_two_phase: bool,
    pub span: Span,
}

impl ReferenceExpression {
    pub fn new(
        span: &Span,
        is_mutable: bool,
        is_raw: bool,
        base: &scoped::Expr,
        context: &mut AnalysisContext<'_>,
    ) -> Result<Self> {
        let mut base = Expression::new(base, context)?;
        if is_mutable {
            // Handing out `&mut` to it is a write as far as the place is concerned.
            base.mark_mutable_place();
        }
        Ok(Self {
            base: Box::new(base),
            is_mutable,
            is_raw,
            is_two_phase: false,
            span: span.clone(),
        })
    }

    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        Ok(Self {
            base: Box::new(self.base.substitute_params(context)?),
            is_mutable: self.is_mutable,
            is_raw: self.is_raw,
            is_two_phase: self.is_two_phase,
            span: self.span.clone(),
        })
    }
}
