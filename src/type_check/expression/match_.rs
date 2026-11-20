use {
    crate::{
        definitions::SubstitutionContext,
        error::{Result, ResultCollector},
        scope_path::ScopePath,
        scoped,
        type_::Type,
        type_check::{
            context::AnalysisContext,
            expression::Expression,
            pattern::{BindingMode, Pattern},
        },
    },
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
};

#[derive(derive_more::Debug, Clone, Serialize, Deserialize)]
pub struct MatchArm {
    pub pattern: Pattern,
    pub guard: Option<Box<Expression>>,
    pub body: Box<Expression>,
    /// The scope holding the pattern's bindings, the guard and the body.
    ///
    /// Assigned by scope initialization for every arm, including the two a `?` desugars
    /// into: their scopes are created there too, so a generated arm is scoped exactly as a
    /// written one is.
    pub scope: ScopePath,
    pub span: Span,
}

impl MatchArm {
    pub fn new(node: &scoped::Arm, context: &mut AnalysisContext<'_>) -> Result<Self> {
        let mut new_context = context.enter_scope(&node.scope);
        let pattern = Pattern::new((*node.pat).clone(), &mut new_context)?;
        let guard = node
            .guard
            .as_ref()
            .map(|expr| Expression::new(expr, &mut new_context))
            .transpose()?
            .map(Box::new);
        let body = Box::new(Expression::new(&node.body, &mut new_context)?);
        Ok(Self {
            pattern,
            guard,
            body,
            scope: node.scope.clone(),
            span: node.span.clone(),
        })
    }

    pub fn resolve(&mut self, context: &mut AnalysisContext<'_>) -> Result<()> {
        let mut results = ResultCollector::new(context.error_level, &self.span);
        let mut new_context = context.enter_scope(&self.scope);
        results.add(
            self.pattern
                .resolve(&mut new_context, Some(BindingMode::Move)),
        );
        if let Some(guard) = &mut self.guard {
            results.add(guard.resolve(&mut new_context));
        }
        results.add(self.body.resolve(&mut new_context));
        results.into()
    }

    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        Ok(Self {
            pattern: self.pattern.substitute_params(context)?,
            guard: self
                .guard
                .as_ref()
                .map(|guard| guard.substitute_params(context))
                .transpose()?
                .map(Box::new),
            body: Box::new(self.body.substitute_params(context)?),
            scope: self.scope.clone(),
            span: self.span.clone(),
        })
    }
}

#[derive(derive_more::Debug, Clone, Serialize, Deserialize)]
pub struct MatchExpression {
    pub base: Box<Expression>,
    pub arms: Vec<MatchArm>,
    #[debug(skip)]
    pub span: Span,
}

impl MatchExpression {
    pub fn new(
        span: &Span,
        scrutinee: &scoped::Expr,
        arms: &[scoped::Arm],
        context: &mut AnalysisContext<'_>,
    ) -> Result<Self> {
        Ok(Self {
            base: Box::new(Expression::new(scrutinee, context)?),
            arms: arms
                .iter()
                .map(|arm| MatchArm::new(arm, context))
                .collect::<Result<_>>()?,
            span: span.clone(),
        })
    }

    pub fn resolve(&mut self, context: &mut AnalysisContext<'_>, self_type: &Type) -> Result<()> {
        let mut results = ResultCollector::new(context.error_level, &self.span);
        results.add(self.base.resolve(context));
        for arm in &mut self.arms {
            results.add(arm.resolve(context));
            results.add(context.equalize_types(
                &arm.pattern.type_,
                &arm.pattern.syn_repr.span(),
                &self.base.type_,
                Some(&self.base.span),
            ));
        }
        let every_arm_diverges = self.arms.iter().all(|arm| arm.body.type_.is_never());
        for arm in &self.arms {
            // Do not assign `!` type to the match if the branch has `!` type.
            // Otherwise, `!` would propagate to other non-diverging branches, which is incorrect.
            if every_arm_diverges || !arm.body.type_.is_never() {
                results.add(context.equalize_types(
                    &arm.body.type_,
                    &arm.body.span,
                    self_type,
                    Some(&self.span),
                ));
            }
        }
        results.into()
    }

    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        Ok(Self {
            base: Box::new(self.base.substitute_params(context)?),
            arms: self
                .arms
                .iter()
                .map(|arm| arm.substitute_params(context))
                .collect::<Result<Vec<_>>>()?,
            span: self.span.clone(),
        })
    }
}
