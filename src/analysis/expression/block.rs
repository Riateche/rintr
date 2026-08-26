use {
    crate::{
        analysis::{Block, context::AnalysisContext},
        context::InterpreterContext,
        error::{ErrorLevel, Result, ResultCollector},
        execution::{ExecutionContext, ExpressionOutput, ExpressionOutput2},
        scope_path::ScopePathComponent,
        type_::Type,
    },
    derive_more::From,
    indexmap::IndexMap,
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
    syn::spanned::Spanned,
};

// Potentially with a label.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BlockExpression {
    // from syn_repr: label
    pub block: Block,
    pub syn_repr: SynExprBlock,
}

impl BlockExpression {
    pub fn new(
        syn_repr: impl Into<SynExprBlock>,
        context: &mut AnalysisContext<'_>,
    ) -> Result<Self> {
        let syn_repr = syn_repr.into();
        let mut new_context = context.enter_scope(ScopePathComponent::block(syn_repr.block()));
        let block = Block::new(syn_repr.block().clone(), &mut new_context)?;
        Ok(Self { block, syn_repr })
    }

    pub fn resolve(&mut self, context: &mut AnalysisContext<'_>, self_type: &Type) -> Result<()> {
        let mut results = ResultCollector::new(context.error_level, &self.syn_repr.block().span());
        let mut new_context = context.enter_scope(ScopePathComponent::block(self.syn_repr.block()));
        results.add(self.block.resolve(&mut new_context, None));
        drop(new_context);
        for (type_, span) in self.block.returned_types() {
            results.add(context.equalize_types(&type_, &span, self_type, None));
        }
        results.into()
    }

    pub fn execute(&self, context: &mut ExecutionContext<'_, '_>) -> Result<ExpressionOutput> {
        // Locals are keyed by binding site, so a block needs no scope of its own.
        self.block.execute(context)
    }

    pub fn execute2(&self, context: &mut ExecutionContext<'_, '_>) -> Result<ExpressionOutput2> {
        self.block.execute2(context)
    }

    pub fn substitute_params(
        &self,
        context: &InterpreterContext,
        span: &Span,
        mapping: &IndexMap<Type, Type>,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        Ok(Self {
            block: self
                .block
                .substitute_params(context, span, mapping, error_level)?,
            syn_repr: self.syn_repr.clone(),
        })
    }
}

#[derive(Debug, Clone, From, Serialize, Deserialize)]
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
