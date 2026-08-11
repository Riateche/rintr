use {
    crate::{
        analysis::{expression::Expression, function::FunctionAnalysisContext},
        error::{Result, ResultCollector},
        type_::Type,
    },
    syn::spanned::Spanned,
};

#[derive(Debug, Clone)]
pub struct ReturnExpression {
    pub value: Option<Box<Expression>>,
    pub syn_repr: syn::ExprReturn,
}

impl ReturnExpression {
    pub fn new(
        syn_repr: syn::ExprReturn,
        context: &mut FunctionAnalysisContext<'_>,
    ) -> Result<Self> {
        Ok(Self {
            value: syn_repr
                .expr
                .as_ref()
                .map(|expr| Expression::new((**expr).clone(), context))
                .transpose()?
                .map(Box::new),
            syn_repr,
        })
    }

    pub fn resolve(
        &mut self,
        context: &mut FunctionAnalysisContext<'_>,
        self_type: &Type,
    ) -> Result<()> {
        let mut results = ResultCollector::new(context.error_level, &self.syn_repr.span());
        if let Some(value) = &mut self.value {
            results.add(value.resolve(context));
        }
        results.add(context.equalize_types(self_type, &self.syn_repr.span(), &Type::Never, None));
        results.into()
    }
}
