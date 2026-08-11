use {
    crate::{
        analysis::{expression::Expression, function::FunctionAnalysisContext},
        error::{Result, ResultCollector},
        type_::Type,
    },
    syn::spanned::Spanned,
};

#[derive(Debug, Clone)]
pub struct AssignExpression {
    pub left: Box<Expression>,
    pub right: Box<Expression>,
    pub syn_repr: syn::ExprAssign,
}

impl AssignExpression {
    pub fn new(
        syn_repr: syn::ExprAssign,
        context: &mut FunctionAnalysisContext<'_>,
    ) -> Result<Self> {
        Ok(Self {
            left: Box::new(Expression::new((*syn_repr.left).clone(), context)?),
            right: Box::new(Expression::new((*syn_repr.right).clone(), context)?),
            syn_repr,
        })
    }

    pub fn resolve(
        &mut self,
        context: &mut FunctionAnalysisContext<'_>,
        self_type: &Type,
    ) -> Result<()> {
        let mut results = ResultCollector::new(context.error_level, &self.syn_repr.span());
        results.add(self.left.resolve(context));
        results.add(self.right.resolve(context));
        results.add(context.equalize_types(self_type, &self.syn_repr.span(), &Type::UNIT, None));
        results.add(context.equalize_types(
            &self.left.type_,
            &self.left.syn_repr.span(),
            &self.right.type_,
            Some(&self.right.syn_repr.span()),
        ));
        // TODO: verify that left is a valid place expression.
        results.into()
    }
}
