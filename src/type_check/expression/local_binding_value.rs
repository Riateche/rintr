use {
    crate::{definitions::SubstitutionContext, error::Result, type_check::LocalId},
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LocalBindingValueExpression {
    pub local_id: LocalId,
    pub span: Span,
}

impl LocalBindingValueExpression {
    pub fn substitute_params(&self, _context: SubstitutionContext<'_>) -> Result<Self> {
        // The binding's type lives in `FunctionAnalysisContext::locals`, not here, and
        // `LocalBindingIdent` has identity semantics, so there is nothing to substitute.
        Ok(self.clone())
    }
}
