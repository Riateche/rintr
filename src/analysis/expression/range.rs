use {
    crate::{
        analysis::{context::AnalysisContext, expression::Expression},
        bail,
        context::InterpreterContext,
        error::{ErrorLevel, Result, unsupported},
        execution::{ExecutionContext, ExpressionOutput, ExpressionOutput2},
        type_::Type,
    },
    indexmap::IndexMap,
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RangeExpression {
    pub start: Option<Box<Expression>>,
    // from syn_repr: limits
    pub end: Option<Box<Expression>>,
    pub syn_repr: syn::ExprRange,
}

impl RangeExpression {
    pub fn new(syn_repr: syn::ExprRange, context: &mut AnalysisContext<'_>) -> Result<Self> {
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

    pub fn resolve(&mut self, context: &mut AnalysisContext<'_>, _self_type: &Type) -> Result<()> {
        bail!(unsupported(
            &self.syn_repr,
            "range expression",
            context.error_level
        ));
    }

    pub fn execute(&self, context: &mut ExecutionContext<'_, '_>) -> Result<ExpressionOutput> {
        bail!(unsupported(
            &self.syn_repr,
            "range expression",
            context.error_level
        ));
    }

    pub fn execute2(&self, context: &mut ExecutionContext<'_, '_>) -> Result<ExpressionOutput2> {
        bail!(unsupported(
            &self.syn_repr,
            "range expression",
            context.error_level
        ));
    }

    pub fn substitute_params(
        &self,
        context: &InterpreterContext,
        span: &Span,
        mapping: &IndexMap<Type, Type>,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        Ok(Self {
            start: self
                .start
                .as_ref()
                .map(|start| start.substitute_params(context, span, mapping, error_level))
                .transpose()?
                .map(Box::new),
            end: self
                .end
                .as_ref()
                .map(|end| end.substitute_params(context, span, mapping, error_level))
                .transpose()?
                .map(Box::new),
            syn_repr: self.syn_repr.clone(),
        })
    }
}
