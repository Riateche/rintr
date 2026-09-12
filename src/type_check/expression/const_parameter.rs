use {
    crate::{
        definitions::{ConstParameter, ConstParameterValue, ParamMapping},
        error::Result,
        type_::Type,
        type_check::context::AnalysisContext,
    },
    serde::{Deserialize, Serialize},
    syn::spanned::Spanned,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConstParameterExpression {
    pub param: ConstParameter,
    pub type_: Type,
    pub value: Option<ConstParameterValue>,
    pub syn_repr: syn::ExprPath,
}

impl ConstParameterExpression {
    pub fn new(param: ConstParameter, type_: Type, syn_repr: syn::ExprPath) -> Self {
        Self {
            param,
            type_,
            value: None,
            syn_repr,
        }
    }

    pub fn resolve(&mut self, context: &mut AnalysisContext<'_>, self_type: &Type) -> Result<()> {
        context.equalize_types(&self.type_, &self.syn_repr.span(), self_type, None)
    }

    pub fn substitute_params(&self, mapping: &ParamMapping) -> Self {
        let mut new_expr = self.clone();
        if let Some(mapped) = mapping.consts().get(&self.param) {
            match mapped {
                ConstParameterValue::Param(param) => {
                    new_expr.param = param.clone();
                    new_expr.value = None;
                }
                _ => new_expr.value = Some(mapped.clone()),
            }
        }
        new_expr
    }
}
