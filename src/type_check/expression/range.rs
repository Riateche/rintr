use {
    crate::{
        bail,
        definitions::SubstitutionContext,
        error::{Result, unsupported},
        scoped,
        type_::Type,
        type_check::{context::AnalysisContext, expression::Expression},
    },
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
};

#[derive(derive_more::Debug, Clone, Serialize, Deserialize)]
pub struct RangeExpression {
    pub start: Option<Box<Expression>>,
    pub end: Option<Box<Expression>>,
    pub span: Span,
}

impl RangeExpression {
    pub fn new(
        span: &Span,
        start: Option<&scoped::Expr>,
        end: Option<&scoped::Expr>,
        context: &mut AnalysisContext<'_>,
    ) -> Result<Self> {
        Ok(Self {
            start: start
                .map(|expr| Expression::new(expr, context))
                .transpose()?
                .map(Box::new),
            end: end
                .map(|expr| Expression::new(expr, context))
                .transpose()?
                .map(Box::new),
            span: span.clone(),
        })
    }

    pub fn resolve(&mut self, context: &mut AnalysisContext<'_>, _self_type: &Type) -> Result<()> {
        bail!(unsupported(
            &self.span,
            "range expression",
            context.error_level
        ));
    }

    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        Ok(Self {
            start: self
                .start
                .as_ref()
                .map(|start| start.substitute_params(context))
                .transpose()?
                .map(Box::new),
            end: self
                .end
                .as_ref()
                .map(|end| end.substitute_params(context))
                .transpose()?
                .map(Box::new),
            span: self.span.clone(),
        })
    }
}
