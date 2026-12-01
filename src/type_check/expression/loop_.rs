use {
    crate::{
        definitions::SubstitutionContext,
        error::Result,
        scope_path::ScopePath,
        scoped,
        type_check::{block::Block, context::AnalysisContext},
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

    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        Ok(Self {
            body: self.body.substitute_params(context)?,
            scope: self.scope.clone(),
            label: self.label.clone(),
            span: self.span.clone(),
        })
    }
}
