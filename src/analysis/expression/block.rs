use {
    crate::{
        analysis::{Block, function::FunctionAnalysisContext},
        error::{Result, ResultCollector},
        scope_path::ScopePathComponent,
        type_::Type,
    },
    derive_more::From,
    syn::spanned::Spanned,
};

// Potentially with a label.
#[derive(Debug, Clone)]
pub struct BlockExpression {
    // from syn_repr: label
    pub block: Block,
    pub syn_repr: SynExprBlock,
}

impl BlockExpression {
    pub fn new(
        syn_repr: impl Into<SynExprBlock>,
        context: &mut FunctionAnalysisContext<'_>,
    ) -> Result<Self> {
        let syn_repr = syn_repr.into();
        let mut new_context = context.enter_scope(ScopePathComponent::block(syn_repr.block()));
        let block = Block::new(syn_repr.block().clone(), &mut new_context)?;
        Ok(Self { block, syn_repr })
    }

    pub fn resolve(
        &mut self,
        context: &mut FunctionAnalysisContext<'_>,
        self_type: &Type,
    ) -> Result<()> {
        let mut results = ResultCollector::new(context.error_level, &self.syn_repr.block().span());
        let mut new_context = context.enter_scope(ScopePathComponent::block(self.syn_repr.block()));
        results.add(self.block.resolve(&mut new_context, None));
        drop(new_context);
        for (type_, span) in self.block.returned_types() {
            results.add(context.equalize_types(&type_, &span, self_type, None));
        }
        results.into()
    }
}

#[derive(Debug, Clone, From)]
pub enum SynExprBlock {
    Block(syn::ExprBlock),
    Const(syn::ExprConst),
    Unsafe(syn::ExprUnsafe),
}

impl SynExprBlock {
    pub fn block(&self) -> &syn::Block {
        match self {
            SynExprBlock::Block(expr) => &expr.block,
            SynExprBlock::Const(expr) => &expr.block,
            SynExprBlock::Unsafe(expr) => &expr.block,
        }
    }
}
