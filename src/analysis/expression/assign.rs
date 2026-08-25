use {
    crate::{
        analysis::{context::AnalysisContext, expression::Expression},
        context::InterpreterContext,
        error::{ErrorLevel, Result, ResultCollector},
        execution::{ExecutionContext, ExpressionOutput, ExpressionOutput2},
        pass_control_flow, pass_control_flow2,
        type_::Type,
        value::DeferredDeref,
    },
    indexmap::IndexMap,
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
    syn::spanned::Spanned,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AssignExpression {
    pub left: Box<Expression>,
    pub right: Box<Expression>,
    syn_repr: syn::ExprAssign,
}

impl AssignExpression {
    pub fn new(syn_repr: syn::ExprAssign, context: &mut AnalysisContext<'_>) -> Result<Self> {
        Ok(Self {
            left: Box::new(Expression::new((*syn_repr.left).clone(), context)?),
            right: Box::new(Expression::new((*syn_repr.right).clone(), context)?),
            syn_repr,
        })
    }

    pub fn resolve(&mut self, context: &mut AnalysisContext<'_>, self_type: &Type) -> Result<()> {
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

    pub fn execute(&self, context: &mut ExecutionContext<'_, '_>) -> Result<ExpressionOutput> {
        // The right side is evaluated first.
        let right =
            pass_control_flow!(self.right.execute(context)?).into_inner(&self.syn_repr.right)?;
        let left = pass_control_flow!(self.left.execute(context)?);
        let mut left = left.try_write(&self.syn_repr.left)?;
        if let Some(deferred) = left.downcast_mut::<DeferredDeref>() {
            deferred.with_deref_mut(&self.syn_repr.left, true, |left| {
                *left = right;
                Ok(())
            })?;
        } else {
            // TODO: validate place expression.
            *left = right;
        }
        Ok(ExpressionOutput::unit())
    }

    pub fn execute2(&self, context: &mut ExecutionContext<'_, '_>) -> Result<ExpressionOutput2> {
        // The right side is evaluated first.
        let right = pass_control_flow2!(self.right.execute2(context)?);
        let left = pass_control_flow2!(self.left.execute2(context)?);
        // TODO: validate place expression.
        left.set_from(&right)?;
        Ok(ExpressionOutput2::unit())
    }

    pub fn substitute_params(
        &self,
        context: &InterpreterContext,
        span: &Span,
        mapping: &IndexMap<Type, Type>,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        Ok(Self {
            left: Box::new(
                self.left
                    .substitute_params(context, span, mapping, error_level)?,
            ),
            right: Box::new(
                self.right
                    .substitute_params(context, span, mapping, error_level)?,
            ),
            syn_repr: self.syn_repr.clone(),
        })
    }
}
