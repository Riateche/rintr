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

// Potentially with a label.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BlockExpression {
    pub block: Block,
    /// The scope the block's statements belong to, as assigned by scope initialization.
    pub scope: ScopePath,
    /// The label a `'a: { .. }` carries, which a `break 'a x` hands its value to.
    pub label: Option<syn::Label>,
    /// Whether this is an `unsafe { .. }` block.
    pub is_unsafe: bool,
    pub span: Span,
}

impl BlockExpression {
    pub fn new(
        span: &Span,
        label: Option<&syn::Label>,
        is_unsafe: bool,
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
            is_unsafe,
            span: span.clone(),
        })
    }

    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        Ok(Self {
            block: self.block.substitute_params(context)?,
            scope: self.scope.clone(),
            label: self.label.clone(),
            is_unsafe: self.is_unsafe,
            span: self.span.clone(),
        })
    }
}
