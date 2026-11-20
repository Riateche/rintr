use {
    crate::{
        definitions::SubstitutionContext,
        error::Result,
        type_::Type,
        type_check::{
            context::AnalysisContext,
            pattern::{BindingMode, Pattern},
        },
    },
    serde::{Deserialize, Serialize},
    std::sync::Arc,
    syn::spanned::Spanned,
};

#[derive(derive_more::Debug, Clone, Serialize, Deserialize)]
pub struct ParenthesizedPattern {
    pub inner: Box<Pattern>,
    #[serde(with = "serde_rc")]
    #[debug(skip)]
    pub syn_repr: Arc<syn::PatParen>,
}

impl ParenthesizedPattern {
    pub fn new(syn_repr: syn::PatParen, context: &mut AnalysisContext<'_>) -> Result<Self> {
        Ok(Self {
            inner: Box::new(Pattern::new((*syn_repr.pat).clone(), context)?),
            syn_repr: Arc::new(syn_repr),
        })
    }

    pub fn resolve(
        &mut self,
        context: &mut AnalysisContext<'_>,
        self_type: &Type,
        mode: Option<BindingMode>,
    ) -> Result<()> {
        self.inner.resolve(context, mode)?;
        context.equalize_types(&self.inner.type_, &self.syn_repr.span(), self_type, None)
    }

    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        Ok(Self {
            inner: Box::new(self.inner.substitute_params(context)?),
            syn_repr: self.syn_repr.clone(),
        })
    }
}
