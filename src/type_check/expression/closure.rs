use {
    crate::{
        Result, ScopePath,
        definitions::SubstitutionContext,
        scoped,
        type_::Type,
        type_check::{context::AnalysisContext, expression::Expression},
    },
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClosureExpression {
    pub scope_path: ScopePath,
    pub body: Box<Expression>,
    pub span: Span,
}

impl ClosureExpression {
    pub fn new(
        span: &Span,
        scope_path: &ScopePath,
        body: &scoped::Expr,
        context: &mut AnalysisContext<'_>,
    ) -> Result<Self> {
        let mut new_context = context.enter_scope(scope_path);
        let body = Expression::new(body, &mut new_context)?;
        Ok(Self {
            scope_path: scope_path.clone(),
            body: Box::new(body),
            span: span.clone(),
        })
    }

    pub fn resolve(&mut self, context: &mut AnalysisContext<'_>, self_type: &Type) -> Result<()> {
        todo!()
    }

    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        Ok(Self {
            body: Box::new(self.body.substitute_params(context)?),
            scope_path: self.scope_path.clone(),
            span: self.span.clone(),
        })
    }
}
