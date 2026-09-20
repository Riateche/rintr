use {
    crate::{
        definitions::{ConstParameter, ConstParameterValue, SubstitutionContext},
        error::Result,
        type_::Type,
        type_check::context::AnalysisContext,
    },
    serde::{Deserialize, Serialize},
    std::sync::Arc,
    syn::spanned::Spanned,
};

#[derive(derive_more::Debug, Clone, Serialize, Deserialize)]
pub struct ConstParameterExpression {
    pub type_: Type,
    pub value: ConstParameterValue,
    #[serde(with = "serde_rc")]
    #[debug(skip)]
    pub syn_repr: Arc<syn::ExprPath>,
}

impl ConstParameterExpression {
    pub fn new(param: ConstParameter, type_: Type, syn_repr: syn::ExprPath) -> Self {
        Self {
            type_,
            value: param.into(),
            syn_repr: Arc::new(syn_repr),
        }
    }

    pub fn resolve(&mut self, context: &mut AnalysisContext<'_>, self_type: &Type) -> Result<()> {
        context.equalize_types(&self.type_, &self.syn_repr.span(), self_type, None)
    }

    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        Ok(Self {
            type_: self.type_.substitute_params(context)?,
            value: self.value.substitute_params(context.mapping),
            syn_repr: self.syn_repr.clone(),
        })
    }
}
