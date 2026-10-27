use {
    crate::{
        definitions::SubstitutionContext,
        error::{Result, ResultCollector},
        scoped,
        type_::Type,
        type_check::{
            context::{AnalysisContext, MAX_STRENGTH},
            expression::Expression,
        },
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

    pub fn resolve(&mut self, context: &mut AnalysisContext<'_>, self_type: &Type) -> Result<()> {
        let mut results = ResultCollector::new(context.error_level, &self.span);
        results.add(self.left.resolve(context));
        results.add(self.right.resolve(context));
        results.add(context.equalize_types(self_type, &self.span, &Type::UNIT, None));
        // The value assigned is at a coercion site, like an argument or the initializer of
        // an ascribed `let`, and it is the place that decides the type: `p = q` where `p`
        // is a `*const T` accepts a `*mut T`. Within a round, a type
        // the body has only just derived is still recorded as the inference variable it
        // started as -- the substitution reaches the expression at the top of the next
        // round -- so a place whose type comes from a field or an index reads as unknown
        // here. Equalizing against it would make the value's type the place's, which is
        // backwards: the place decides, and the coercion a later round would have made
        // then has no way back. Fall back to equalizing once nothing else is making
        // progress, which is what types `let p; p = 1;`, where the place has no other
        // source for its type.
        let place_type_known = !self.left.type_.is_inference_variable()
            || context.strength >= MAX_STRENGTH
            || context.ensure_full_resolution;
        if place_type_known && !context.coerce(&mut self.right, &self.left.type_)? {
            results.add(context.equalize_types(
                &self.left.type_,
                &self.left.span,
                &self.right.type_,
                Some(&self.right.span),
            ));
        }
        // TODO: verify that left is a valid place expression.
        results.into()
    }

    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        Ok(Self {
            left: Box::new(self.left.substitute_params(context)?),
            right: Box::new(self.right.substitute_params(context)?),
            span: self.span.clone(),
        })
    }
}
