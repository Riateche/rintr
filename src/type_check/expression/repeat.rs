//! Repeat expressions, `[value; N]`.
//!
//! The length is a const value, evaluated once at construction the same way a const generic
//! argument is, so it can be a literal or a const parameter in scope. It stays a
//! `ConstParameterValue` all the way into the executable representation, where substitution
//! turns a parameter into a count.

use {
    crate::{
        Error, ErrorId,
        definitions::{ConstParameterValue, SubstitutionContext, evaluate_const_param_expr},
        error::{Result, ResultCollector},
        type_::{ArrayType, Type},
        type_check::{context::AnalysisContext, expression::Expression},
    },
    serde::{Deserialize, Serialize},
    std::sync::Arc,
    syn::spanned::Spanned,
};

/// An array literal constructed from one repeated element: `[0u8; N]`.
#[derive(derive_more::Debug, Clone, Serialize, Deserialize)]
pub struct RepeatExpression {
    pub value: Box<Expression>,
    pub length: ConstParameterValue,
    #[serde(with = "serde_rc")]
    #[debug(skip)]
    pub syn_repr: Arc<syn::ExprRepeat>,
}

impl RepeatExpression {
    pub fn new(syn_repr: syn::ExprRepeat, context: &mut AnalysisContext<'_>) -> Result<Self> {
        // Evaluated here rather than in `resolve`, which runs once per iteration of the
        // resolution loop: the length is fixed by the syntax and must not be re-derived.
        let length = evaluate_const_param_expr(
            context.interpreter,
            &context.scope_path,
            &syn_repr.len,
            &Type::USIZE,
            context.knowns,
            context.error_level,
        )?;
        Ok(Self {
            value: Box::new(Expression::new((*syn_repr.expr).clone(), context)?),
            length,
            syn_repr: Arc::new(syn_repr),
        })
    }

    pub fn resolve(&mut self, context: &mut AnalysisContext<'_>, self_type: &Type) -> Result<()> {
        let mut results = ResultCollector::new(context.error_level, &self.syn_repr.span());
        results.add(self.value.resolve(context));

        // Push an annotation down first, so `let a: [u8; 4] = [1; 4]` types its literal in
        // the same pass.
        if let Type::Array(self_type) = self_type {
            results.add(context.equalize_types(
                &self.value.type_,
                &self.value.syn_repr.span(),
                self_type.item(),
                Some(&self.syn_repr.span()),
            ));
        }
        let new_self_type = Type::from(ArrayType::new(
            self.value.type_.clone(),
            self.length.clone(),
        ));
        results.add(context.equalize_types(&new_self_type, &self.syn_repr.span(), self_type, None));

        // `[value; N]` copies `value` into every element, so it needs `Copy` -- for every
        // `N`, as in Rust, where the exemption is for a `const` operand rather than a short
        // array. Only checked on the final pass and only for a settled type: mid-inference
        // the element type is still an unknown, which is not `Copy` and not yet wrong. A
        // generic element type is skipped entirely, so `fn f<T>(x: T) { [x; 2]; }` is caught
        // at the call site rather than here.
        if context.ensure_full_resolution
            && !self.value.type_.has_type_params()
            && !context
                .interpreter
                .is_copy(&self.value.type_, context.knowns)
        {
            results.add(Err(Error::new(
                ErrorId::TraitBoundNotSatisfied,
                &self.value.syn_repr.span(),
                format!(
                    "the trait bound `{}: Copy` is not satisfied",
                    self.value.type_
                ),
                "repeated value must be `Copy`",
                context.error_level,
            )));
        }
        results.into()
    }

    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        Ok(Self {
            value: Box::new(self.value.substitute_params(context)?),
            length: self.length.substitute_params(context.mapping),
            syn_repr: self.syn_repr.clone(),
        })
    }
}
