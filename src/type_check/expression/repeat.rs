//! Repeat expressions, `[value; N]`.
//!
//! The length is a const value, evaluated once at construction the same way a const generic
//! argument is, so it can be a literal or a const parameter in scope. It stays a
//! `ConstParameterValue` all the way into the executable representation, where substitution
//! turns a parameter into a count.

use {
    crate::{
        definitions::{ConstParameterValue, SubstitutionContext, evaluate_const_param_expr},
        error::Result,
        scoped,
        type_::Type,
        type_check::{context::AnalysisContext, expression::Expression},
    },
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
};

/// An array literal constructed from one repeated element: `[0u8; N]`.
#[derive(derive_more::Debug, Clone, Serialize, Deserialize)]
pub struct RepeatExpression {
    pub value: Box<Expression>,
    pub length: ConstParameterValue,
    pub span: Span,
}

impl RepeatExpression {
    pub fn new(
        span: &Span,
        len: &syn::Expr,
        value: &scoped::Expr,
        context: &mut AnalysisContext<'_>,
    ) -> Result<Self> {
        // Evaluated here rather than in `resolve`, which runs once per iteration of the
        // resolution loop: the length is fixed by the syntax and must not be re-derived.
        let length = evaluate_const_param_expr(
            context.definitions,
            &context.scope_path,
            len,
            &Type::USIZE,
            context.knowns,
            context.error_level,
        )?;
        Ok(Self {
            value: Box::new(Expression::new(value, context)?),
            length,
            span: span.clone(),
        })
    }

    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        Ok(Self {
            value: Box::new(self.value.substitute_params(context)?),
            length: self.length.substitute_params(context.mapping),
            span: self.span.clone(),
        })
    }
}
