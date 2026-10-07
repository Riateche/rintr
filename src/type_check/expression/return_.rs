use {
    crate::{
        definitions::SubstitutionContext,
        error::{Result, ResultCollector},
        type_::Type,
        type_check::{context::AnalysisContext, expression::Expression},
    },
    derive_more::From,
    quote::ToTokens,
    serde::{Deserialize, Serialize},
    std::sync::Arc,
    syn::spanned::Spanned,
};

#[derive(derive_more::Debug, Clone, From, Serialize, Deserialize)]
pub enum SynExprReturn {
    Return(
        #[serde(with = "serde_rc")]
        #[debug(skip)]
        Arc<syn::ExprReturn>,
    ),
    Try(
        #[serde(with = "serde_rc")]
        #[debug(skip)]
        Arc<syn::ExprTry>,
    ),
}

impl ToTokens for SynExprReturn {
    fn to_tokens(&self, tokens: &mut proc_macro2::TokenStream) {
        match self {
            SynExprReturn::Return(expr) => expr.to_tokens(tokens),
            SynExprReturn::Try(expr) => expr.to_tokens(tokens),
        }
    }
}

#[derive(derive_more::Debug, Clone, Serialize, Deserialize)]
pub struct ReturnExpression {
    pub value: Option<Box<Expression>>,
    #[debug(skip)]
    pub syn_repr: SynExprReturn,
}

impl ReturnExpression {
    pub fn new(syn_repr: syn::ExprReturn, context: &mut AnalysisContext<'_>) -> Result<Self> {
        Ok(Self {
            value: syn_repr
                .expr
                .as_ref()
                .map(|expr| Expression::new((**expr).clone(), context))
                .transpose()?
                .map(Box::new),
            syn_repr: Arc::new(syn_repr).into(),
        })
    }

    pub fn resolve(&mut self, context: &mut AnalysisContext<'_>, self_type: &Type) -> Result<()> {
        let mut results = ResultCollector::new(context.error_level, &self.syn_repr.span());
        if let Some(value) = &mut self.value {
            results.add(value.resolve(context));
        }
        // Whatever is returned has to match the return type of the enclosing function.
        if let Some(fn_type) = context.type_.as_fn() {
            let return_type = fn_type.return_type().clone();
            let (value_type, value_span) = match &self.value {
                Some(value) => (value.type_.clone(), value.syn_repr.span().into_owned()),
                None => (Type::UNIT, self.syn_repr.span().into_owned()),
            };
            results.add(context.equalize_types(&value_type, &value_span, &return_type, None));
        }
        results.add(context.equalize_types(self_type, &self.syn_repr.span(), &Type::Never, None));
        results.into()
    }

    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        Ok(Self {
            value: self
                .value
                .as_ref()
                .map(|value| value.substitute_params(context))
                .transpose()?
                .map(Box::new),
            syn_repr: self.syn_repr.clone(),
        })
    }
}
