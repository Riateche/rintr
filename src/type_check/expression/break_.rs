use {
    crate::{
        ErrorId,
        definitions::SubstitutionContext,
        error::{Result, ResultCollector},
        scoped,
        type_::Type,
        type_check::{context::AnalysisContext, expression::Expression, label::Label},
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

    pub fn resolve(&mut self, context: &mut AnalysisContext<'_>, self_type: &Type) -> Result<()> {
        let mut results = ResultCollector::new(context.error_level, &self.span);
        if let Some(value) = &mut self.value {
            results.add(value.resolve(context));
        }
        let label = self.label.clone().map(Label::from);
        results.add(context.reject_jump_out_of_closure(
            "break",
            ErrorId::BreakOutsideLoop,
            label.as_ref(),
            &self.span,
        ));
        results.add(self.check_value_against_target(context));
        results.add(context.equalize_types(self_type, &self.span, &Type::Never, None));
        results.into()
    }

    /// A `break` hands its value to the `loop` or labeled block it leaves, so the two have
    /// to agree. That construct's own `resolve` cannot check this: it only ever sees its
    /// body's tail expression, and `break` is the other way it produces a value.
    ///
    /// The value is also coerced, the way the expression a block or a `return` hands back
    /// is.
    fn check_value_against_target(&mut self, context: &mut AnalysisContext<'_>) -> Result<()> {
        let label = self.label.clone().map(Label::from);
        // A `break` that targets nothing at all is reported during lowering, where jump
        // destinations are worked out; there is nothing to check it against here.
        let Some(target) = context.break_target(label.as_ref()) else {
            return Ok(());
        };
        // A `while` or `for` loop has nothing to hand a value to. Carrying one anyway is
        // rejected during lowering, where the destination a `break` writes to is worked
        // out -- checking it here as well would only replace that message with a worse one.
        let Some(break_type) = target.break_type.clone() else {
            return Ok(());
        };
        let Some(value) = &mut self.value else {
            return context.equalize_types(&Type::UNIT, &self.span, &break_type, None);
        };
        if context.coerce(value, &break_type)? {
            return Ok(());
        }
        let (value_type, value_span) = (value.type_.clone(), value.span.clone());
        context.equalize_types(&value_type, &value_span, &break_type, None)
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
