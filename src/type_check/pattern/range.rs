use {
    crate::{definitions::SubstitutionContext, error::Result, type_check::Expression},
    serde::{Deserialize, Serialize},
    std::sync::Arc,
};

// NOTE: range patterns are not supported yet, so this type is never constructed
// and `Pattern::resolve` rejects it.
#[derive(derive_more::Debug, Clone, Serialize, Deserialize)]
pub struct RangePattern {
    pub start: Option<Box<Expression>>,
    // from syn_repr: limits
    pub end: Option<Box<Expression>>,
    #[serde(with = "serde_rc")]
    #[debug(skip)]
    pub syn_repr: Arc<syn::PatRange>,
}

impl RangePattern {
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
            syn_repr: self.syn_repr.clone(),
        })
    }
}
