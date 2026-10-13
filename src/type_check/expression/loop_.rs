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
        },
    },
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
};

#[derive(derive_more::Debug, Clone, Serialize, Deserialize)]
pub struct LoopExpression {
    pub body: Block,
    /// The scope of the loop body, as assigned by scope initialization.
    pub scope: ScopePath,
    pub label: Option<syn::Label>,
    pub span: Span,
}

impl LoopExpression {
    pub fn new(
        span: &Span,
        label: Option<&syn::Label>,
        scope: &ScopePath,
        body: &scoped::Block,
        context: &mut AnalysisContext<'_>,
    ) -> Result<Self> {
        let mut new_context = context.enter_scope(scope);
        let body = Block::new(body, &mut new_context)?;
        Ok(Self {
            body,
            scope: scope.clone(),
            label: label.cloned(),
            span: span.clone(),
        })
    }

    pub fn resolve(&mut self, context: &mut AnalysisContext<'_>, self_type: &Type) -> Result<()> {
        let mut results = ResultCollector::new(context.error_level, &self.span);
        // `break x` is the only way a `loop` produces a value.
        // Every `break` inside checks itself against the target pushed here.
        let mut new_context = context.enter_break_target(
            &self.scope,
            BreakTarget::loop_(self.label.clone().map(Into::into), self_type.clone()),
        );
        results.add(self.body.resolve(&mut new_context, None));
        drop(new_context);
        let (last_expr_type, last_expr_span) = self.body.returned_expr_type();
        results.add(context.equalize_types(&last_expr_type, &last_expr_span, &Type::UNIT, None));
        results.into()
    }

    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        Ok(Self {
            body: self.body.substitute_params(context)?,
            scope: self.scope.clone(),
            label: self.label.clone(),
            span: self.span.clone(),
        })
    }
}
