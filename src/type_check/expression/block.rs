use {
    crate::{
        definitions::SubstitutionContext,
        error::{Result, ResultCollector},
        scope_path::ScopePathComponent,
        type_::Type,
        type_check::{
            block::Block,
            context::{AnalysisContext, BreakTarget, MAX_STRENGTH},
        },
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
        let component = ScopePathComponent::block(self.syn_repr.block());
        // A labeled block can be left by `break 'a x`, which produces the block's value
        // just as its tail expression does. Every such `break` checks itself against the
        // target pushed here; an unlabeled block has no way to be left early.
        let mut new_context = match self.syn_repr.label() {
            Some(label) => context.enter_break_target(
                component,
                BreakTarget::labeled_block(label.clone().into(), self_type.clone()),
            ),
            None => context.enter_scope(component),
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
        let wait_for_breaks = self.syn_repr.label().is_some()
            && self_type.is_unknown()
            && context.strength < MAX_STRENGTH
            && !context.ensure_full_resolution;
        if !wait_for_breaks {
            let (type_, span) = self.block.returned_expr_type();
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

    pub fn label(&self) -> Option<&syn::Label> {
        match self {
            SynExprBlock::Block(expr) => expr.label.as_ref(),
            SynExprBlock::Const(_) | SynExprBlock::Unsafe(_) => None,
        }
    }
}
