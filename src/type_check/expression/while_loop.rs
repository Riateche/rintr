use {
    crate::{
        definitions::SubstitutionContext,
        error::Result,
        scope_path::ScopePath,
        scoped,
        type_check::{block::Block, context::AnalysisContext, expression::condition::Condition},
    },
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
};

/// `while CONDITION { .. }`, where the condition may bind: `while let PAT = EXPR`, or a chain
/// of such subconditions and plain conditions joined by `&&`.
#[derive(derive_more::Debug, Clone, Serialize, Deserialize)]
pub struct WhileLoopExpression {
    pub condition: Condition,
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
        condition: &scoped::Condition,
        body: &scoped::Block,
        context: &mut AnalysisContext<'_>,
    ) -> Result<Self> {
        let mut new_context = context.enter_scope(scope);
        let condition = Condition::new(condition, &mut new_context)?;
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

    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        Ok(Self {
            condition: self.condition.substitute_params(context)?,
            body: self.body.substitute_params(context)?,
            scope: self.scope.clone(),
            label: self.label.clone(),
            while_span: self.while_span.clone(),
            span: self.span.clone(),
        })
    }
}
