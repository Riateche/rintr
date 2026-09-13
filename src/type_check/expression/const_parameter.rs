use {
    crate::{
        ErrorLevel,
        definitions::{ConstParameter, ConstParameterValue, ParamMapping},
        error::Result,
        packages::Definitions,
        type_::Type,
        type_check::context::AnalysisContext,
    },
    serde::{Deserialize, Serialize},
    syn::spanned::Spanned,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConstParameterExpression {
    pub type_: Type,
    pub value: ConstParameterValue,
    pub syn_repr: syn::ExprPath,
}

impl ConstParameterExpression {
    pub fn new(param: ConstParameter, type_: Type, syn_repr: syn::ExprPath) -> Self {
        Self {
            type_,
            value: param.into(),
            syn_repr,
        }
    }

    pub fn resolve(&mut self, context: &mut AnalysisContext<'_>, self_type: &Type) -> Result<()> {
        context.equalize_types(&self.type_, &self.syn_repr.span(), self_type, None)
    }

    pub fn substitute_params(
        &self,
        context: Definitions<'_>,
        mapping: &ParamMapping,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        Ok(Self {
            type_: self
                .type_
                .substitute_params(context, mapping, error_level)?,
            value: self.value.substitute_params(mapping),
            syn_repr: self.syn_repr.clone(),
        })
    }
}
