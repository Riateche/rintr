use {
    crate::{
        definitions::SubstitutionContext,
        error::{Result, ResultCollector},
        scope_path::ScopePath,
        scoped,
        type_::Type,
        type_check::{
            block::Block,
            context::{AnalysisContext, BreakTarget, MAX_STRENGTH},
        },
    },
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
};

// Potentially with a label.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BlockExpression {
    pub block: Block,
    /// The scope the block's statements belong to, as assigned by scope initialization.
    pub scope: ScopePath,
    /// The label a `'a: { .. }` carries, which a `break 'a x` hands its value to.
    pub label: Option<syn::Label>,
    pub span: Span,
}

impl BlockExpression {
    pub fn new(
        span: &Span,
        label: Option<&syn::Label>,
        scope: &ScopePath,
        block: &scoped::Block,
        context: &mut AnalysisContext<'_>,
    ) -> Result<Self> {
        let mut new_context = context.enter_scope(scope);
        let block = Block::new(block, &mut new_context)?;
        Ok(Self {
            block,
            scope: scope.clone(),
            label: label.cloned(),
            span: span.clone(),
        })
    }

    pub fn resolve(&mut self, context: &mut AnalysisContext<'_>, self_type: &Type) -> Result<()> {
        let mut results = ResultCollector::new(context.error_level, &self.span);
        // A labeled block can be left by `break 'a x`, which produces the block's value
        // just as its tail expression does. Every such `break` checks itself against the
        // target pushed here; an unlabeled block has no way to be left early.
        let mut new_context = match &self.label {
            Some(label) => context.enter_break_target(
                &self.scope,
                BreakTarget::labeled_block(label.clone().into(), self_type.clone()),
            ),
            None => context.enter_scope(&self.scope),
        };
        results.add(self.block.resolve(&mut new_context, None));
        drop(new_context);
        // A labeled block takes its value from its tail expression or from `break 'a x`,
        // and which of the two is reachable is not known until the body's types settle: a
        // `break` statement is typed `Never` only once it has been resolved, so the tail
        // type derived before that is `()`. Pinning a type that is still being inferred to
        // that would stick -- and so would the `Never` of the round after, which coerces to
        // anything and would leave the `break` agreeing with it rather than correcting it.
        // Wait for the `break`s to have their say, and fall back to the tail only when
        // nothing else is making progress: a labeled block with no `break` in it does take
        // its value from its tail, and one that never reaches its end really is of type `!`.
        let wait_for_breaks = self.label.is_some()
            && self_type.is_unknown()
            && context.strength < MAX_STRENGTH
            && !context.ensure_full_resolution;
        if !wait_for_breaks {
            // The tail is a coercion site toward the block's type, the same way a function
            // body's tail is one toward the return type: a block required to produce a
            // `*const T` accepts a tail that produces a `*mut T`.
            if !self.block.coerce_returned_expr(context, self_type)? {
                let (type_, span) = self.block.returned_expr_type();
                results.add(context.equalize_types(&type_, &span, self_type, None));
            }
        }
        results.into()
    }

    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        Ok(Self {
            block: self.block.substitute_params(context)?,
            scope: self.scope.clone(),
            label: self.label.clone(),
            span: self.span.clone(),
        })
    }
}
