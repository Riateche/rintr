use {
    crate::{
        definitions::SubstitutionContext,
        error::Result,
        type_::Type,
        type_check::{LocalId, context::AnalysisContext},
    },
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LocalBindingValueExpression {
    pub binding_ident: LocalId,
    pub span: Span,
}

impl LocalBindingValueExpression {
    pub fn resolve(&mut self, context: &mut AnalysisContext<'_>, self_type: &Type) -> Result<()> {
        let type_ = context.local_type(&self.binding_ident)?;
        context.equalize_types(&type_, &self.span, self_type, None)
    }

    pub fn substitute_params(&self, _context: SubstitutionContext<'_>) -> Result<Self> {
        // The binding's type lives in `FunctionAnalysisContext::locals`, not here, and
        // `LocalBindingIdent` has identity semantics, so there is nothing to substitute.
        Ok(self.clone())
    }
}
