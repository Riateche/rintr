use crate::{
    analysis::{expression::Expression, function::FunctionAnalysisContext},
    bail,
    error::{Result, unsupported},
    type_::Type,
};

#[derive(Debug, Clone)]
pub struct RangeExpression {
    pub start: Option<Box<Expression>>,
    // from syn_repr: limits
    pub end: Option<Box<Expression>>,
    pub syn_repr: syn::ExprRange,
}

impl RangeExpression {
    pub fn new(
        syn_repr: syn::ExprRange,
        context: &mut FunctionAnalysisContext<'_>,
    ) -> Result<Self> {
        Ok(Self {
            start: syn_repr
                .start
                .as_ref()
                .map(|expr| Expression::new((**expr).clone(), context))
                .transpose()?
                .map(Box::new),
            end: syn_repr
                .end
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
        _self_type: &Type,
    ) -> Result<()> {
        bail!(unsupported(
            &self.syn_repr,
            "range expression",
            context.error_level
        ));
    }
}
