use {
    crate::{
        definitions::SubstitutionContext,
        error::{Result, ResultCollector},
        scope_path::ScopePath,
        scoped,
        type_::Type,
        type_check::{block::Block, context::AnalysisContext, expression::Expression},
    },
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
};

#[derive(derive_more::Debug, Clone, Serialize, Deserialize)]
pub struct IfExpression {
    pub condition: Box<Expression>,
    pub then: Block,
    pub else_: Option<Box<Expression>>,
    /// The scope holding the condition and the then branch, as assigned by scope
    /// initialization. The `else` branch is not in it.
    pub if_then_scope: ScopePath,
    pub span: Span,
}

impl IfExpression {
    pub fn new(
        span: &Span,
        if_then_scope: &ScopePath,
        condition: &scoped::Expr,
        then: &scoped::Block,
        else_: Option<&scoped::Expr>,
        context: &mut AnalysisContext<'_>,
    ) -> Result<Self> {
        let mut new_context = context.enter_scope(if_then_scope);
        let condition = Box::new(Expression::new(condition, &mut new_context)?);
        let then = Block::new(then, &mut new_context)?;
        drop(new_context);
        Ok(Self {
            condition,
            then,
            else_: else_
                .map(|expr| Expression::new(expr, context))
                .transpose()?
                .map(Box::new),
            if_then_scope: if_then_scope.clone(),
            span: span.clone(),
        })
    }

    pub fn resolve(&mut self, context: &mut AnalysisContext<'_>, self_type: &Type) -> Result<()> {
        let mut results = ResultCollector::new(context.error_level, &self.span);
        let mut new_context = context.enter_scope(&self.if_then_scope);
        results.add(self.condition.resolve(&mut new_context));
        results.add(self.then.resolve(&mut new_context, None));
        drop(new_context);
        if let Some(else_) = &mut self.else_ {
            results.add(else_.resolve(context));
        }
        if context.strength >= 1 {
            results.add(context.equalize_types(
                &self.condition.type_,
                &self.condition.span,
                &Type::BOOL,
                None,
            ));
        }
        let (then_last_expr_type, then_last_expr_span) = self.then.returned_expr_type();

        if let Some(else_) = &self.else_ {
            results.add(context.equalize_types(
                &then_last_expr_type,
                &then_last_expr_span,
                self_type,
                Some(&self.span),
            ));
            results.add(context.equalize_types(
                &then_last_expr_type,
                &then_last_expr_span,
                &else_.type_,
                Some(&else_.span),
            ));
        } else {
            results.add(context.equalize_types(
                &then_last_expr_type,
                &then_last_expr_span,
                &Type::UNIT,
                None,
            ));
            // Without an else branch the expression itself is a unit value, whatever
            // the branch does.
            results.add(context.equalize_types(self_type, &self.span, &Type::UNIT, None));
        }
        results.into()
    }

    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        Ok(Self {
            condition: Box::new(self.condition.substitute_params(context)?),
            then: self.then.substitute_params(context)?,
            else_: self
                .else_
                .as_ref()
                .map(|else_| else_.substitute_params(context))
                .transpose()?
                .map(Box::new),
            if_then_scope: self.if_then_scope.clone(),
            span: self.span.clone(),
        })
    }
}
