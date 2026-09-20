use {
    crate::{
        definitions::SubstitutionContext,
        error::{Result, ResultCollector, WithErrSpan},
        type_::Type,
        type_check::{context::AnalysisContext, expression::Expression},
    },
    serde::{Deserialize, Serialize},
    std::sync::Arc,
    syn::spanned::Spanned,
};

#[derive(derive_more::Debug, Clone, Serialize, Deserialize)]
pub struct CastExpression {
    pub base: Box<Expression>,
    pub destination_type: Type,
    #[serde(with = "serde_rc")]
    #[debug(skip)]
    pub syn_repr: Arc<syn::ExprCast>,
}

impl CastExpression {
    pub fn new(syn_repr: syn::ExprCast, context: &mut AnalysisContext<'_>) -> Result<Self> {
        Ok(Self {
            base: Box::new(Expression::new((*syn_repr.expr).clone(), context)?),
            destination_type: context.parse_type(&syn_repr.ty)?,
            syn_repr: Arc::new(syn_repr),
        })
    }

    pub fn resolve(&mut self, context: &mut AnalysisContext<'_>, self_type: &Type) -> Result<()> {
        let mut results = ResultCollector::new(context.error_level, &self.syn_repr.span());
        let destination_type = results.add_value(
            self.destination_type
                .substitute_params(context.substitution(context.current_type_substitutions))
                .or_err_span(&self.syn_repr.span()),
        );

        results.add(self.base.resolve(context));
        if let Some(destination_type) = destination_type {
            self.destination_type = destination_type;
            results.add(context.equalize_types(
                self_type,
                &self.syn_repr.span(),
                &self.destination_type,
                Some(&self.syn_repr.ty.span()),
            ));
        }
        results.into()
    }

    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        Ok(Self {
            base: Box::new(self.base.substitute_params(context)?),
            destination_type: self.destination_type.substitute_params(context)?,
            syn_repr: self.syn_repr.clone(),
        })
    }
}
