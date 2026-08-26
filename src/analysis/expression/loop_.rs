use {
    crate::{
        analysis::{Block, context::AnalysisContext},
        context::InterpreterContext,
        error::{ErrorLevel, Result, ResultCollector},
        execution::{
            ExecutionContext, ExpressionOutput, ExpressionOutput2, LoopOutcome, LoopOutcome2,
            handle_loop_iteration, handle_loop_iteration2,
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
pub struct LoopExpression {
    pub body: Block,
    pub syn_repr: syn::ExprLoop,
}

impl LoopExpression {
    pub fn new(syn_repr: syn::ExprLoop, context: &mut AnalysisContext<'_>) -> Result<Self> {
        let mut new_context = context.enter_scope(ScopePathComponent::block(&syn_repr.body));
        let body = Block::new(syn_repr.body.clone(), &mut new_context)?;
        Ok(Self { body, syn_repr })
    }

    pub fn resolve(&mut self, context: &mut AnalysisContext<'_>, _self_type: &Type) -> Result<()> {
        let mut results = ResultCollector::new(context.error_level, &self.syn_repr.span());
        let mut new_context = context.enter_scope(ScopePathComponent::block(&self.syn_repr.body));
        results.add(self.body.resolve(&mut new_context, None));
        drop(new_context);
        let (last_expr_type, last_expr_span) = self.body.last_expr_type();
        results.add(context.equalize_types(&last_expr_type, &last_expr_span, &Type::UNIT, None));
        // TODO: look for matching breaks inside body and equalize break value types.
        results.into()
    }

    pub fn execute(&self, context: &mut ExecutionContext<'_, '_>) -> Result<ExpressionOutput> {
        let label = self.syn_repr.label.clone().map(Into::into);
        loop {
            match handle_loop_iteration(self.body.execute(context)?, label.as_ref()) {
                LoopOutcome::Continue => {}
                LoopOutcome::Finished(output) => return Ok(output),
            }
        }
    }

    pub fn execute2(&self, context: &mut ExecutionContext<'_, '_>) -> Result<ExpressionOutput2> {
        let label = self.syn_repr.label.clone().map(Into::into);
        loop {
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
            body: self
                .body
                .substitute_params(context, span, mapping, error_level)?,
            syn_repr: self.syn_repr.clone(),
        })
    }
}
