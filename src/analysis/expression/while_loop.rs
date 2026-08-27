use {
    crate::{
        analysis::{Block, context::AnalysisContext, expression::Expression},
        bail,
        context::InterpreterContext,
        error::{Error, ErrorId, ErrorLevel, Result, ResultCollector},
        execution::{
            ExecutionContext, ExpressionOutput, ExpressionOutput2, LoopOutcome, LoopOutcome2,
            bool_value, handle_loop_iteration, handle_loop_iteration2,
        },
        scope_path::ScopePathComponent,
        type_::Type,
    },
    indexmap::IndexMap,
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
    syn::spanned::Spanned,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WhileLoopExpression {
    pub condition: Box<Expression>,
    pub body: Block,
    pub syn_repr: syn::ExprWhile,
}

impl WhileLoopExpression {
    pub fn new(syn_repr: syn::ExprWhile, context: &mut AnalysisContext<'_>) -> Result<Self> {
        let mut new_context = context.enter_scope(ScopePathComponent::while_(&syn_repr));
        let condition = Box::new(Expression::new((*syn_repr.cond).clone(), &mut new_context)?);
        let body = Block::new(syn_repr.body.clone(), &mut new_context)?;
        Ok(Self {
            condition,
            body,
            syn_repr,
        })
    }

    pub fn resolve(&mut self, context: &mut AnalysisContext<'_>, self_type: &Type) -> Result<()> {
        let mut results = ResultCollector::new(context.error_level, &self.syn_repr.span());
        let mut new_context = context.enter_scope(ScopePathComponent::while_(&self.syn_repr));
        results.add(self.condition.resolve(&mut new_context));
        results.add(self.body.resolve(&mut new_context, None));
        drop(new_context);
        results.add(context.equalize_types(
            &self.condition.type_,
            &self.condition.syn_repr.span(),
            &Type::BOOL,
            None,
        ));
        let (last_expr_type, last_expr_span) = self.body.last_expr_type();
        results.add(context.equalize_types(&last_expr_type, &last_expr_span, &Type::UNIT, None));
        // A `while` loop always produces a unit value.
        results.add(context.equalize_types(self_type, &self.syn_repr.span(), &Type::UNIT, None));
        // TODO: forbid breaks with value inside while loop
        results.into()
    }

    pub fn execute(&self, context: &mut ExecutionContext<'_, '_>) -> Result<ExpressionOutput> {
        let label = self.syn_repr.label.clone().map(Into::into);
        loop {
            let condition = match self.condition.execute(context)? {
                ExpressionOutput::Value(value) => value,
                // A `break`/`continue` in the condition is handled like one in the body,
                // but an unlabeled one has no loop to target: this loop's own body never
                // ran, so it cannot be what is being left.
                ExpressionOutput::Break(request) if request.label.is_none() => {
                    bail!(Error::new(
                        ErrorId::BreakWithoutLabelInCondition,
                        &request.span,
                        "`break` with no label in the condition of a `while` loop",
                        "unlabeled `break` in the condition of a `while` loop",
                        context.error_level,
                    ));
                }
                ExpressionOutput::Continue(request) if request.label.is_none() => {
                    bail!(Error::new(
                        ErrorId::ContinueWithoutLabelInCondition,
                        &request.span,
                        "`continue` with no label in the condition of a `while` loop",
                        "unlabeled `continue` in the condition of a `while` loop",
                        context.error_level,
                    ));
                }
                other => match handle_loop_iteration(other, label.as_ref()) {
                    LoopOutcome::Continue => continue,
                    LoopOutcome::Finished(output) => return Ok(output),
                },
            };
            if !bool_value(&condition, &self.syn_repr.cond, context.error_level)? {
                return Ok(ExpressionOutput::unit());
            }
            match handle_loop_iteration(self.body.execute(context)?, label.as_ref()) {
                LoopOutcome::Continue => {}
                LoopOutcome::Finished(output) => return Ok(output),
            }
        }
    }

    pub fn execute2(&self, context: &mut ExecutionContext<'_, '_>) -> Result<ExpressionOutput2> {
        let label = self.syn_repr.label.clone().map(Into::into);
        loop {
            let condition = match self.condition.execute2(context)? {
                ExpressionOutput2::Value(value) => value,
                // A `break`/`continue` in the condition is handled like one in the body,
                // but an unlabeled one has no loop to target: this loop's own body never
                // ran, so it cannot be what is being left.
                ExpressionOutput2::Break(request) if request.label.is_none() => {
                    bail!(Error::new(
                        ErrorId::BreakWithoutLabelInCondition,
                        &request.span,
                        "`break` with no label in the condition of a `while` loop",
                        "unlabeled `break` in the condition of a `while` loop",
                        context.error_level,
                    ));
                }
                ExpressionOutput2::Continue(request) if request.label.is_none() => {
                    bail!(Error::new(
                        ErrorId::ContinueWithoutLabelInCondition,
                        &request.span,
                        "`continue` with no label in the condition of a `while` loop",
                        "unlabeled `continue` in the condition of a `while` loop",
                        context.error_level,
                    ));
                }
                other => match handle_loop_iteration2(other, label.as_ref()) {
                    LoopOutcome2::Continue => continue,
                    LoopOutcome2::Finished(output) => return Ok(output),
                },
            };
            if !condition.load_value()? {
                return Ok(ExpressionOutput2::unit());
            }
            match handle_loop_iteration2(self.body.execute2(context)?, label.as_ref()) {
                LoopOutcome2::Continue => {}
                LoopOutcome2::Finished(output) => return Ok(output),
            }
        }
    }

    pub fn substitute_params(
        &self,
        context: &InterpreterContext,
        span: &Span,
        mapping: &IndexMap<Type, Type>,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        Ok(Self {
            condition: Box::new(self.condition.substitute_params(
                context,
                span,
                mapping,
                error_level,
            )?),
            body: self
                .body
                .substitute_params(context, span, mapping, error_level)?,
            syn_repr: self.syn_repr.clone(),
        })
    }
}
