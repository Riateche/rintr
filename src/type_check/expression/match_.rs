use {
    crate::{
        definitions::SubstitutionContext,
        error::Result,
        scope_path::ScopePath,
        scoped,
        type_check::{context::AnalysisContext, expression::Expression, pattern::Pattern},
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
