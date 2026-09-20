use {
    crate::{
        definitions::SubstitutionContext,
        error::{Result, ResultCollector},
        type_::Type,
        type_check::{context::AnalysisContext, expression::Expression},
    },
    serde::{Deserialize, Serialize},
    std::sync::Arc,
    syn::spanned::Spanned,
};

#[derive(derive_more::Debug, Clone, Serialize, Deserialize)]
pub struct ParenthesizedExpression {
    pub inner: Box<Expression>,
    #[serde(with = "serde_rc")]
    #[debug(skip)]
    pub syn_repr: Arc<syn::ExprParen>,
}

impl ParenthesizedExpression {
    pub fn new(syn_repr: syn::ExprParen, context: &mut AnalysisContext<'_>) -> Result<Self> {
        Ok(Self {
            inner: Box::new(Expression::new((*syn_repr.expr).clone(), context)?),
            syn_repr: Arc::new(syn_repr),
        })
    }

    pub fn resolve(&mut self, context: &mut AnalysisContext<'_>, self_type: &Type) -> Result<()> {
        let mut results = ResultCollector::new(context.error_level, &self.syn_repr.span());
        results.add(self.inner.resolve(context));
        results.add(context.equalize_types(
            self_type,
            &self.syn_repr.span(),
            &self.inner.type_,
            None,
        ));
        results.into()
    }

    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        Ok(Self {
            inner: Box::new(self.inner.substitute_params(context)?),
            syn_repr: self.syn_repr.clone(),
        })
    }
}
