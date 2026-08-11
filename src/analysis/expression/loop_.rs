use {
    crate::{
        analysis::{Block, function::FunctionAnalysisContext},
        error::{Result, ResultCollector},
        scope_path::ScopePathComponent,
        type_::Type,
    },
    syn::spanned::Spanned,
};

#[derive(Debug, Clone)]
pub struct LoopExpression {
    pub body: Block,
    pub syn_repr: syn::ExprLoop,
}

impl LoopExpression {
    pub fn new(syn_repr: syn::ExprLoop, context: &mut FunctionAnalysisContext<'_>) -> Result<Self> {
        let mut new_context = context.enter_scope(ScopePathComponent::block(&syn_repr.body));
        let body = Block::new(syn_repr.body.clone(), &mut new_context)?;
        Ok(Self { body, syn_repr })
    }

    pub fn resolve(
        &mut self,
        context: &mut FunctionAnalysisContext<'_>,
        _self_type: &Type,
    ) -> Result<()> {
        let mut results = ResultCollector::new(context.error_level, &self.syn_repr.span());
        let mut new_context = context.enter_scope(ScopePathComponent::block(&self.syn_repr.body));
        results.add(self.body.resolve(&mut new_context, None));
        drop(new_context);
        let (last_expr_type, last_expr_span) = self.body.last_expr_type();
        results.add(context.equalize_types(&last_expr_type, &last_expr_span, &Type::UNIT, None));
        // TODO: look for matching breaks inside body and equalize break value types.
        results.into()
    }
}
