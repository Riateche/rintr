use {
    crate::{
        definitions::{ConstDefinition, SubstitutionContext},
        error::Result,
    },
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
};

#[derive(derive_more::Debug, Clone, Serialize, Deserialize)]
pub struct ConstExpression {
    pub definition: ConstDefinition,
    pub span: Span,
}

impl ConstExpression {
    pub fn new(definition: ConstDefinition, span: &Span) -> Self {
        Self {
            definition,
            span: span.clone(),
        }
    }

    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        Ok(Self {
            definition: self.definition.substitute_params(context)?,
            span: self.span.clone(),
        })
    }
}
