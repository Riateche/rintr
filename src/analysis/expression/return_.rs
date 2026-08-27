use {
    crate::{
        analysis::{context::AnalysisContext, expression::Expression},
        context::InterpreterContext,
        error::{ErrorLevel, Result, ResultCollector},
        execution::{
            ExecutionContext, ExpressionOutput, ExpressionOutput2, ReturnRequest, ReturnRequest2,
        },
        pass_control_flow, pass_control_flow2,
        type_::Type,
    },
    indexmap::IndexMap,
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
    syn::spanned::Spanned,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReturnExpression {
    pub value: Option<Box<Expression>>,
    pub syn_repr: syn::ExprReturn,
}

impl ReturnExpression {
    pub fn new(syn_repr: syn::ExprReturn, context: &mut AnalysisContext<'_>) -> Result<Self> {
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

    pub fn resolve(&mut self, context: &mut AnalysisContext<'_>, self_type: &Type) -> Result<()> {
        let mut results = ResultCollector::new(context.error_level, &self.syn_repr.span());
        if let Some(value) = &mut self.value {
            results.add(value.resolve(context));
        }
        // Whatever is returned has to match the return type of the enclosing function.
        if let Some(fn_type) = context.type_.as_fn() {
            let return_type = fn_type.return_type().clone();
            let (value_type, value_span) = match &self.value {
                Some(value) => (value.type_.clone(), value.syn_repr.span().into_owned()),
                None => (Type::UNIT, self.syn_repr.span().into_owned()),
            };
            results.add(context.equalize_types(&value_type, &value_span, &return_type, None));
        }
        results.add(context.equalize_types(self_type, &self.syn_repr.span(), &Type::Never, None));
        results.into()
    }

    pub fn execute(&self, context: &mut ExecutionContext<'_, '_>) -> Result<ExpressionOutput> {
        let value = match &self.value {
            Some(value) => Some(pass_control_flow!(value.execute(context)?)),
            None => None,
        };
        Ok(ExpressionOutput::Return(ReturnRequest {
            // Point at the returned value when there is one: that's what a type
            // mismatch would be about.
            span: match &self.syn_repr.expr {
                Some(value) => value.span().into_owned(),
                None => self.syn_repr.span().into_owned(),
            },
            value,
        }))
    }

    pub fn execute2(&self, context: &mut ExecutionContext<'_, '_>) -> Result<ExpressionOutput2> {
        let value = match &self.value {
            Some(value) => Some(pass_control_flow2!(value.execute2(context)?)),
            None => None,
        };
        Ok(ExpressionOutput2::Return(ReturnRequest2 {
            // Point at the returned value when there is one: that's what a type
            // mismatch would be about.
            span: match &self.syn_repr.expr {
                Some(value) => value.span().into_owned(),
                None => self.syn_repr.span().into_owned(),
            },
            value,
        }))
    }

    pub fn substitute_params(
        &self,
        context: &InterpreterContext,
        span: &Span,
        mapping: &IndexMap<Type, Type>,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        Ok(Self {
            value: self
                .value
                .as_ref()
                .map(|value| value.substitute_params(context, span, mapping, error_level))
                .transpose()?
                .map(Box::new),
            syn_repr: self.syn_repr.clone(),
        })
    }
}
