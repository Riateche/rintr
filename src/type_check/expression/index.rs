//! Indexing through `Index` and `IndexMut` implementations.
//!
//! `a[i]` is sugar for `*Index::index(&a, i)`, or `*IndexMut::index_mut(&mut a, i)` where
//! the result is written through. As with `Deref`, one pair of brackets becomes two nodes:
//! the call, and a real reference dereference of the `&Output` it returned. That second one
//! is what downstream sees -- lowering turns it into a
//! [`Projection::Deref`](crate::execution::Projection), so `a[i]` is a place that can be
//! read, assigned, and handed out by reference, with no indexing support needed below
//! analysis.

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

// Temporary representation, should be promoted to `CallExpression`.
#[derive(derive_more::Debug, Clone, Serialize, Deserialize)]
pub struct IndexExpression {
    pub base: Box<Expression>,
    pub index: Box<Expression>,
    /// Whether the indexed place is written through, so the call needs `IndexMut` and the
    /// derefs reaching the base need `DerefMut`.
    ///
    /// Neither the call nor the deref nodes exist until `promote` builds them, so the flag is
    /// recorded here at construction and handed to them when they are built.
    pub is_mutable_place: bool,
    /// Span of the opening bracket, which an indexing failure is reported against.
    pub bracket_span: Span,
    pub span: Span,
}

impl IndexExpression {
    pub fn new(
        span: &Span,
        bracket_span: &Span,
        base: &scoped::Expr,
        index: &scoped::Expr,
        context: &mut AnalysisContext<'_>,
    ) -> Result<Self> {
        Ok(Self {
            base: Box::new(Expression::new(base, context)?),
            index: Box::new(Expression::new(index, context)?),
            is_mutable_place: false,
            bracket_span: bracket_span.clone(),
            span: span.clone(),
        })
    }

    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        Ok(Self {
            base: Box::new(self.base.substitute_params(context)?),
            index: Box::new(self.index.substitute_params(context)?),
            is_mutable_place: self.is_mutable_place,
            bracket_span: self.bracket_span.clone(),
            span: self.span.clone(),
        })
    }
}
