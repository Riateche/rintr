use {
    crate::{
        analysis::{expression::Expression, function::FunctionAnalysisContext},
        error::{Result, ResultCollector},
        type_::Type,
    },
    syn::spanned::Spanned,
};

#[derive(Debug, Clone)]
pub struct ArrayExpression {
    pub elements: Vec<Expression>,
    pub syn_repr: syn::ExprArray,
}

impl ArrayExpression {
    pub fn new(
        syn_repr: syn::ExprArray,
        context: &mut FunctionAnalysisContext<'_>,
    ) -> Result<Self> {
        Ok(Self {
            elements: syn_repr
                .elems
                .iter()
                .map(|element| Expression::new(element.clone(), context))
                .collect::<Result<_>>()?,
            syn_repr,
        })
    }

    pub fn resolve(
        &mut self,
        context: &mut FunctionAnalysisContext<'_>,
        self_type: &Type,
    ) -> Result<()> {
        let mut results = ResultCollector::new(context.error_level, &self.syn_repr.span());
        for item in &mut self.elements {
            results.add(item.resolve(context));
            results.add(context.equalize_types(
                &item.type_,
                &item.syn_repr.span(),
                self_type,
                Some(&self.syn_repr.span()),
            ));
        }
        results.into()
    }
}
