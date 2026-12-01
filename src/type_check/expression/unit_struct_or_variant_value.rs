use {
    crate::{
        definitions::{StructOrVariantDefinition, SubstitutionContext},
        error::Result,
    },
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
};

#[derive(derive_more::Debug, Clone, Serialize, Deserialize)]
pub struct UnitStructOrVariantValueExpression {
    pub definition: StructOrVariantDefinition,
    pub span: Span,
}

impl UnitStructOrVariantValueExpression {
    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        Ok(Self {
            definition: self.definition.substitute_params(context)?,
            span: self.span.clone(),
        })
    }
}
