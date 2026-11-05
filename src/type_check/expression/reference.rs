use {
    crate::{
        definitions::SubstitutionContext,
        error::{Result, ResultCollector},
        scoped,
        type_::{PointerType, RefType, Type},
        type_check::{context::AnalysisContext, expression::Expression},
    },
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReferenceExpression {
    pub base: Box<Expression>,
    pub is_mutable: bool,
    /// `&raw const base` or `&raw mut base`: the same address, typed as a raw pointer.
    pub is_raw: bool,
    pub span: Span,
}

impl ReferenceExpression {
    pub fn new(
        span: &Span,
        is_mutable: bool,
        is_raw: bool,
        base: &scoped::Expr,
        context: &mut AnalysisContext<'_>,
    ) -> Result<Self> {
        let mut base = Expression::new(base, context)?;
        if is_mutable {
            // Handing out `&mut` to it is a write as far as the place is concerned.
            base.mark_mutable_place();
        }
        Ok(Self {
            base: Box::new(base),
            is_mutable,
            is_raw,
            span: span.clone(),
        })
    }

    pub fn resolve(&mut self, context: &mut AnalysisContext<'_>, self_type: &Type) -> Result<()> {
        let mut results = ResultCollector::new(context.error_level, &self.span);
        results.add(self.base.resolve(context));
        let type_: Type = if self.is_raw {
            PointerType::new(self.base.type_.clone(), self.is_mutable).into()
        } else {
            RefType::new(self.base.type_.clone(), self.is_mutable).into()
        };
        results.add(context.equalize_types(&type_, &self.span, self_type, None));
        results.into()
    }

    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        Ok(Self {
            base: Box::new(self.base.substitute_params(context)?),
            is_mutable: self.is_mutable,
            is_raw: self.is_raw,
            span: self.span.clone(),
        })
    }
}
