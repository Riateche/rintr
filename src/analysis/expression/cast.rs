use {
    crate::{
        analysis::{expression::Expression, function::FunctionAnalysisContext},
        error::{Result, ResultCollector},
        type_::Type,
    },
    syn::spanned::Spanned,
};

#[derive(Debug, Clone)]
pub struct CastExpression {
    pub inner: Box<Expression>,
    pub destination_type: Type,
    pub syn_repr: syn::ExprCast,
}

impl CastExpression {
    pub fn new(syn_repr: syn::ExprCast, context: &mut FunctionAnalysisContext<'_>) -> Result<Self> {
        Ok(Self {
            inner: Box::new(Expression::new((*syn_repr.expr).clone(), context)?),
            destination_type: context.parse_type(&syn_repr.ty)?,
            syn_repr,
        })
    }

    pub fn resolve(
        &mut self,
        context: &mut FunctionAnalysisContext<'_>,
        self_type: &Type,
    ) -> Result<()> {
        let mut results = ResultCollector::new(context.error_level, &self.syn_repr.span());
        let destination_type = results.add_value(self.destination_type.substitute_params(
            context.interpreter,
            &self.syn_repr.span(),
            context.current_type_substitutions,
            context.error_level,
        ));

        results.add(self.inner.resolve(context));
        if let Some(destination_type) = destination_type {
            self.destination_type = destination_type;
            results.add(context.equalize_types(
                self_type,
                &self.syn_repr.span(),
                &self.destination_type,
                Some(&self.syn_repr.ty.span()),
            ));
        }
        results.into()
    }
}
