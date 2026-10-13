use {
    crate::{
        definitions::{ConstParameter, ConstParameterValue, SubstitutionContext},
        error::Result,
        type_::Type,
        type_check::context::AnalysisContext,
    },
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
};

#[derive(derive_more::Debug, Clone, Serialize, Deserialize)]
pub struct ConstParameterExpression {
    pub type_: Type,
    pub value: ConstParameterValue,
    pub span: Span,
}

impl ConstParameterExpression {
    pub fn new(param: ConstParameter, type_: Type, span: &Span) -> Self {
        Self {
            type_,
            value: param.into(),
            span: span.clone(),
        }
    }

    pub fn resolve(&mut self, context: &mut AnalysisContext<'_>, self_type: &Type) -> Result<()> {
        context.equalize_types(&self.type_, &self.span, self_type, None)
    }

    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        Ok(Self {
            type_: self.type_.substitute_params(context)?,
            value: self.value.substitute_params(context.mapping),
            span: self.span.clone(),
        })
    }
}
