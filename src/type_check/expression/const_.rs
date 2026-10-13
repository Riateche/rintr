use {
    crate::{
        definitions::{ConstDefinition, SubstitutionContext},
        error::{Result, WithErrSpan},
        type_::Type,
        type_check::context::AnalysisContext,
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

    pub fn resolve(&mut self, context: &mut AnalysisContext<'_>, self_type: &Type) -> Result<()> {
        self.definition = self
            .definition
            .substitute_params(context.substitution(context.current_type_substitutions))
            .or_err_span(&self.span)?;

        context.equalize_types(self.definition.type_(), &self.span, self_type, None)
    }

    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        Ok(Self {
            definition: self.definition.substitute_params(context)?,
            span: self.span.clone(),
        })
    }
}
