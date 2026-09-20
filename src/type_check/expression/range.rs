use {
    crate::{
        bail,
        definitions::SubstitutionContext,
        error::{Result, unsupported},
        type_::Type,
        type_check::{context::AnalysisContext, expression::Expression},
    },
    serde::{Deserialize, Serialize},
    std::sync::Arc,
};

#[derive(derive_more::Debug, Clone, Serialize, Deserialize)]
pub struct RangeExpression {
    pub start: Option<Box<Expression>>,
    // from syn_repr: limits
    pub end: Option<Box<Expression>>,
    #[serde(with = "serde_rc")]
    #[debug(skip)]
    pub syn_repr: Arc<syn::ExprRange>,
}

impl RangeExpression {
    pub fn new(syn_repr: syn::ExprRange, context: &mut AnalysisContext<'_>) -> Result<Self> {
        Ok(Self {
            start: syn_repr
                .start
                .as_ref()
                .map(|expr| Expression::new((**expr).clone(), context))
                .transpose()?
                .map(Box::new),
            end: syn_repr
                .end
                .as_ref()
                .map(|expr| Expression::new((**expr).clone(), context))
                .transpose()?
                .map(Box::new),
            syn_repr: Arc::new(syn_repr),
        })
    }

    pub fn resolve(&mut self, context: &mut AnalysisContext<'_>, _self_type: &Type) -> Result<()> {
        bail!(unsupported(
            &self.syn_repr,
            "range expression",
            context.error_level
        ));
    }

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
