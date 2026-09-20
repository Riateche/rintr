use {
    crate::{
        definitions::SubstitutionContext,
        error::{Result, ResultCollector},
        scope_path::ScopePathComponent,
        type_::Type,
        type_check::{block::Block, context::AnalysisContext},
    },
    derive_more::From,
    serde::{Deserialize, Serialize},
    std::sync::Arc,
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

    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        Ok(Self {
            block: self.block.substitute_params(context)?,
            syn_repr: self.syn_repr.clone(),
        })
    }
}

#[derive(derive_more::Debug, Clone, From, Serialize, Deserialize)]
pub enum SynExprBlock {
    Block(
        #[serde(with = "serde_rc")]
        #[debug(skip)]
        Arc<syn::ExprBlock>,
    ),
    Const(
        #[serde(with = "serde_rc")]
        #[debug(skip)]
        Arc<syn::ExprConst>,
    ),
    Unsafe(
        #[serde(with = "serde_rc")]
        #[debug(skip)]
        Arc<syn::ExprUnsafe>,
    ),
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
