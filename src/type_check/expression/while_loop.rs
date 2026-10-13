use {
    crate::{
        definitions::SubstitutionContext,
        error::{Result, ResultCollector},
        scope_path::ScopePath,
        scoped,
        type_::Type,
        type_check::{
            block::Block,
            context::{AnalysisContext, BreakTarget},
            expression::Expression,
        },
    },
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
};

#[derive(derive_more::Debug, Clone, Serialize, Deserialize)]
pub struct WhileLoopExpression {
    pub condition: Box<Expression>,
    pub body: Block,
    /// The scope holding the condition and the body, as assigned by scope initialization.
    pub scope: ScopePath,
    pub label: Option<syn::Label>,
    /// Span of the `while` keyword, which the `break` the lowering inserts is attributed to.
    pub while_span: Span,
    pub span: Span,
}

impl WhileLoopExpression {
    pub fn new(
        span: &Span,
        label: Option<&syn::Label>,
        while_span: &Span,
        scope: &ScopePath,
        condition: &scoped::Expr,
        body: &scoped::Block,
        context: &mut AnalysisContext<'_>,
    ) -> Result<Self> {
        let mut new_context = context.enter_scope(scope);
        let condition = Box::new(Expression::new(condition, &mut new_context)?);
        let body = Block::new(body, &mut new_context)?;
        Ok(Self {
            condition,
            body,
            scope: scope.clone(),
            label: label.cloned(),
            while_span: while_span.clone(),
            span: span.clone(),
        })
    }

    pub fn resolve(&mut self, context: &mut AnalysisContext<'_>, self_type: &Type) -> Result<()> {
        let mut results = ResultCollector::new(context.error_level, &self.span);
        // A `while` loop always produces `()`, so a `break` leaving it has no value to
        // check against it.
        let mut new_context = context.enter_break_target(
            &self.scope,
            BreakTarget::unit_loop(self.label.clone().map(Into::into)),
        );
        results.add(self.condition.resolve(&mut new_context));
        results.add(self.body.resolve(&mut new_context, None));
        drop(new_context);
        results.add(context.equalize_types(
            &self.condition.type_,
            &self.condition.span,
            &Type::BOOL,
            None,
        ));
        let (last_expr_type, last_expr_span) = self.body.returned_expr_type();
        results.add(context.equalize_types(&last_expr_type, &last_expr_span, &Type::UNIT, None));
        // A `while` loop always produces a unit value.
        results.add(context.equalize_types(self_type, &self.span, &Type::UNIT, None));
        results.into()
    }

    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        Ok(Self {
            condition: Box::new(self.condition.substitute_params(context)?),
            body: self.body.substitute_params(context)?,
            scope: self.scope.clone(),
            label: self.label.clone(),
            while_span: self.while_span.clone(),
            span: self.span.clone(),
        })
    }
}
