use {
    crate::{
        bail,
        definitions::SubstitutionContext,
        error::{ErrorLevel, Result, ResultCollector},
        scope_path::ScopePath,
        scoped,
        type_::Type,
        type_check::{
            block::Block, context::AnalysisContext, expression::Expression, pattern::Pattern,
        },
    },
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
};

/// `if let PAT = SCRUTINEE { .. } else { .. }`.
#[derive(derive_more::Debug, Clone, Serialize, Deserialize)]
pub struct IfLetExpression {
    /// The scope holding the scrutinee, the pattern and the then branch, as assigned by
    /// scope initialization. The `else` branch is not in it.
    pub if_then_scope: ScopePath,
    pub scrutinee: Box<Expression>,
    pub pattern: Pattern,
    pub then: Block,
    pub else_: Option<Box<Expression>>,
    pub span: Span,
}

impl IfLetExpression {
    /// Build the expression for an `if` whose condition is a `let`.
    ///
    /// The caller decides which of the two `if` kinds this is, by looking at the condition.
    pub fn new(
        span: &Span,
        pat: &syn::Pat,
        if_then_scope: &ScopePath,
        scrutinee: &scoped::Expr,
        then: &scoped::Block,
        else_: Option<&scoped::Expr>,
        context: &mut AnalysisContext<'_>,
    ) -> Result<Self> {
        // The pattern's bindings are in scope for the scrutinee and the then branch, which
        // is what this scope is; the `else` branch is a block scope of its own.
        let mut new_context = context.enter_scope(if_then_scope);
        let scrutinee = Box::new(Expression::new(scrutinee, &mut new_context)?);
        let pattern = Pattern::new(pat.clone(), &mut new_context)?;
        let then = Block::new(then, &mut new_context)?;
        drop(new_context);
        Ok(Self {
            scrutinee,
            pattern,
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
        results.add(self.scrutinee.resolve(&mut new_context));
        results.add(self.pattern.resolve(&mut new_context));
        results.add(self.then.resolve(&mut new_context, None));
        drop(new_context);
        // The pattern matches the value, so it has the value's type.
        results.add(context.equalize_types(
            &self.pattern.type_,
            &self.pattern.syn_repr.span(),
            &self.scrutinee.type_,
            Some(&self.scrutinee.span),
        ));
        if let Some(else_) = &mut self.else_ {
            results.add(else_.resolve(context));
        }

        let (then_type, then_span) = self.then.returned_expr_type();
        if let Some(else_) = &self.else_ {
            results.add(context.equalize_types(
                &then_type,
                &then_span,
                self_type,
                Some(&self.span),
            ));
            results.add(context.equalize_types(
                &then_type,
                &then_span,
                &else_.type_,
                Some(&else_.span),
            ));
        } else {
            // Without an `else` there is nothing to produce when the pattern doesn't match,
            // so both the branch and the expression are unit.
            results.add(context.equalize_types(&then_type, &then_span, &Type::UNIT, None));
            results.add(context.equalize_types(self_type, &self.span, &Type::UNIT, None));
        }
        results.into()
    }

    /// The type both branches produce, for the temporary an `Anywhere` destination needs.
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
            scrutinee: Box::new(self.scrutinee.substitute_params(context)?),
            pattern: self.pattern.substitute_params(context)?,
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
