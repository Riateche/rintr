use {
    crate::{
        analysis::{
            Block, expression::Expression, function::FunctionAnalysisContext, pattern::Pattern,
        },
        error::{Result, ResultCollector},
        scope_path::ScopePathComponent,
        type_::Type,
    },
    syn::spanned::Spanned,
};

#[derive(Debug, Clone)]
pub struct ForLoopExpression {
    pub pattern: Pattern,
    pub iterator: Box<Expression>,
    pub body: Block,
    pub syn_repr: syn::ExprForLoop,
}

impl ForLoopExpression {
    pub fn new(
        syn_repr: syn::ExprForLoop,
        context: &mut FunctionAnalysisContext<'_>,
    ) -> Result<Self> {
        let iterator = Box::new(Expression::new((*syn_repr.expr).clone(), context)?);
        let mut new_context = context.enter_scope(ScopePathComponent::for_loop(&syn_repr));
        let pattern = Pattern::new((*syn_repr.pat).clone(), &mut new_context)?;
        let body = Block::new(syn_repr.body.clone(), &mut new_context)?;
        Ok(Self {
            pattern,
            iterator,
            body,
            syn_repr,
        })
    }

    pub fn resolve(
        &mut self,
        context: &mut FunctionAnalysisContext<'_>,
        self_type: &Type,
    ) -> Result<()> {
        let mut results = ResultCollector::new(context.error_level, &self.syn_repr.span());
        results.add(self.iterator.resolve(context));
        let mut new_context = context.enter_scope(ScopePathComponent::block(&self.syn_repr.body));
        results.add(self.pattern.resolve(&mut new_context));
        results.add(self.body.resolve(&mut new_context, None));
        drop(new_context);
        // TODO: forbid breaks with value inside for loop
        results.add(context.equalize_types(self_type, &self.syn_repr.span(), &Type::UNIT, None));
        results.into()
    }
}
