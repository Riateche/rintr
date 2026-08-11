use {
    crate::{
        analysis::{expression::Expression, function::FunctionAnalysisContext},
        error::{Result, ResultCollector},
        type_::Type,
    },
    syn::spanned::Spanned,
};

#[derive(Debug, Clone)]
pub struct ParenthesizedExpression {
    pub inner: Box<Expression>,
    pub syn_repr: syn::ExprParen,
}

impl ParenthesizedExpression {
    pub fn new(
        syn_repr: syn::ExprParen,
        context: &mut FunctionAnalysisContext<'_>,
    ) -> Result<Self> {
        Ok(Self {
            inner: Box::new(Expression::new((*syn_repr.expr).clone(), context)?),
            syn_repr,
        })
    }

    pub fn resolve(
        &mut self,
        context: &mut FunctionAnalysisContext<'_>,
        self_type: &Type,
    ) -> Result<()> {
        let mut results = ResultCollector::new(context.error_level, &self.syn_repr.span());
        results.add(self.inner.resolve(context));
        results.add(context.equalize_types(
            self_type,
            &self.syn_repr.span(),
            &self.inner.type_,
            None,
        ));
        results.into()
    }
}
