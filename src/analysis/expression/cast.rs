use {
    crate::{
        analysis::{context::AnalysisContext, expression::Expression},
        context::InterpreterContext,
        error::{ErrorLevel, Result, ResultCollector},
        execution::{
            ExecutionContext, ExpressionOutput, ExpressionOutput2, cast_value, cast_value2,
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
pub struct CastExpression {
    pub base: Box<Expression>,
    pub destination_type: Type,
    pub syn_repr: syn::ExprCast,
}

impl CastExpression {
    pub fn new(syn_repr: syn::ExprCast, context: &mut AnalysisContext<'_>) -> Result<Self> {
        Ok(Self {
            base: Box::new(Expression::new((*syn_repr.expr).clone(), context)?),
            destination_type: context.parse_type(&syn_repr.ty)?,
            syn_repr,
        })
    }

    pub fn resolve(&mut self, context: &mut AnalysisContext<'_>, self_type: &Type) -> Result<()> {
        let mut results = ResultCollector::new(context.error_level, &self.syn_repr.span());
        let destination_type = results.add_value(self.destination_type.substitute_params(
            context.interpreter,
            &self.syn_repr.span(),
            context.current_type_substitutions,
            context.error_level,
        ));

        results.add(self.base.resolve(context));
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

    pub fn execute(&self, context: &mut ExecutionContext<'_, '_>) -> Result<ExpressionOutput> {
        let source = pass_control_flow!(self.base.execute(context)?);
        let value = cast_value(
            &source,
            &self.destination_type,
            &self.syn_repr,
            context.error_level,
        )?;
        Ok(ExpressionOutput::Value(value))
    }

    pub fn execute2(&self, context: &mut ExecutionContext<'_, '_>) -> Result<ExpressionOutput2> {
        let source = pass_control_flow2!(self.base.execute2(context)?);
        let value = cast_value2(
            &source,
            &self.base.type_,
            &context.self_stack_memory()?,
            &self.destination_type,
            &self.syn_repr,
            context.error_level,
        )?;
        Ok(ExpressionOutput2::Value(value))
    }

    pub fn substitute_params(
        &self,
        context: &InterpreterContext,
        span: &Span,
        mapping: &IndexMap<Type, Type>,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        Ok(Self {
            base: Box::new(
                self.base
                    .substitute_params(context, span, mapping, error_level)?,
            ),
            destination_type: self.destination_type.substitute_params(
                context,
                span,
                mapping,
                error_level,
            )?,
            syn_repr: self.syn_repr.clone(),
        })
    }
}
