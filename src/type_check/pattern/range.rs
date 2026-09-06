use {
    crate::{
        error::{ErrorLevel, Result},
        packages::Definitions,
        type_::Type,
        type_check::Expression,
    },
    indexmap::IndexMap,
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
};

// NOTE: range patterns are not supported yet, so this type is never constructed
// and `Pattern::resolve` rejects it.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RangePattern {
    pub start: Option<Box<Expression>>,
    // from syn_repr: limits
    pub end: Option<Box<Expression>>,
    pub syn_repr: syn::PatRange,
}

impl RangePattern {
    pub fn substitute_params(
        &self,
        context: Definitions<'_>,
        span: &Span,
        mapping: &IndexMap<Type, Type>,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        Ok(Self {
            start: self
                .start
                .as_ref()
                .map(|start| start.substitute_params(context, span, mapping, error_level))
                .transpose()?
                .map(Box::new),
            end: self
                .end
                .as_ref()
                .map(|end| end.substitute_params(context, span, mapping, error_level))
                .transpose()?
                .map(Box::new),
            syn_repr: self.syn_repr.clone(),
        })
    }
}
