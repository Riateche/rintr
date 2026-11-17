use {
    crate::{
        bail,
        definitions::SubstitutionContext,
        error::{ErrorLevel, Result, ResultCollector},
        scope_path::ScopePath,
        scoped,
        type_::Type,
        type_check::{
            block::Block,
            context::AnalysisContext,
            expression::{Expression, condition::Condition},
        },
    },
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
};

/// `if CONDITION { .. } else { .. }`, where the condition may bind: `if let PAT = EXPR`, or a
/// chain of such links and plain conditions joined by `&&`.
#[derive(derive_more::Debug, Clone, Serialize, Deserialize)]
pub struct IfExpression {
    pub condition: Condition,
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
        condition: &scoped::Condition,
        then: &scoped::Block,
        else_: Option<&scoped::Expr>,
        context: &mut AnalysisContext<'_>,
    ) -> Result<Self> {
        // The condition's bindings are in scope for the then branch, which is what this
        // scope is; the `else` branch is built outside it and does not see them.
        let mut new_context = context.enter_scope(if_then_scope);
        let condition = Condition::new(condition, &mut new_context)?;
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
        self.condition.resolve(&mut new_context, &mut results);
        results.add(self.then.resolve(&mut new_context, None));
        drop(new_context);
        if let Some(else_) = &mut self.else_ {
            results.add(else_.resolve(context));
        }
        if context.strength >= 1 {
            self.condition.equalize_bools(context, &mut results);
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

    pub fn type_of_branches(&self) -> Type {
        self.else_
            .as_ref()
            .map_or(Type::UNIT, |else_| else_.type_.clone())
    }

    /// The `else` branch, checked to be something that can be lowered as one.
    pub fn else_branch(&self) -> Result<Option<&Expression>> {
        let Some(else_) = &self.else_ else {
            return Ok(None);
        };
        if !else_.kind.is_block() && !else_.kind.is_if() {
            bail!(
                ErrorLevel::Detailed,
                "else is not block or if: {:?}",
                else_.kind
            );
        }
        Ok(Some(else_))
    }

    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        Ok(Self {
            condition: self.condition.substitute_params(context)?,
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
