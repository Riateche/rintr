use {
    crate::{
        definitions::{StaticDefinition, SubstitutionContext},
        error::Result,
    },
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
};

/// A use of a `static`. Unlike [`ConstExpression`](super::ConstExpression), this is a place
/// expression: it names the static's own memory rather than producing a copy of its value.
#[derive(derive_more::Debug, Clone, Serialize, Deserialize)]
pub struct StaticExpression {
    pub definition: StaticDefinition,
    pub span: Span,
}

impl StaticExpression {
    pub fn new(definition: StaticDefinition, span: &Span) -> Self {
        Self {
            definition,
            span: span.clone(),
        }
    }

    pub fn substitute_params(&self, _context: SubstitutionContext<'_>) -> Result<Self> {
        // A static is never generic, so there is nothing to substitute.
        Ok(self.clone())
    }
}
