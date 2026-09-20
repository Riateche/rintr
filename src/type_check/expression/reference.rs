use {
    crate::{
        definitions::SubstitutionContext,
        error::{Result, ResultCollector},
        type_::{RefType, Type},
        type_check::{context::AnalysisContext, expression::Expression},
    },
    derive_more::From,
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
    std::borrow::Cow,
    std::sync::Arc,
    syn::spanned::Spanned,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReferenceExpression {
    // from syn_repr: mutability
    pub base: Box<Expression>,
    pub syn_repr: SynReference,
}

#[derive(derive_more::Debug, Clone, From, Serialize, Deserialize)]
pub enum SynReference {
    Reference(
        #[serde(with = "serde_rc")]
        #[debug(skip)]
        Arc<syn::ExprReference>,
    ),
    MethodReceiver {
        #[serde(with = "serde_rc")]
        #[debug(skip)]
        receiver_expression: Arc<syn::Expr>,
        is_mutable: bool,
    },
}

impl SynReference {
    pub fn is_mutable(&self) -> bool {
        match self {
            SynReference::Reference(expr) => expr.mutability.is_some(),
            SynReference::MethodReceiver { is_mutable, .. } => *is_mutable,
        }
    }

    pub fn span(&self) -> Cow<'_, Span> {
        match self {
            SynReference::Reference(expr) => expr.span(),
            SynReference::MethodReceiver {
                receiver_expression,
                ..
            } => receiver_expression.span(),
        }
    }
}

impl ReferenceExpression {
    pub fn new(syn_repr: syn::ExprReference, context: &mut AnalysisContext<'_>) -> Result<Self> {
        let mut base = Expression::new((*syn_repr.expr).clone(), context)?;
        if syn_repr.mutability.is_some() {
            // Handing out `&mut` to it is a write as far as the place is concerned.
            base.mark_mutable_place();
        }
        Ok(Self {
            base: Box::new(base),
            syn_repr: Arc::new(syn_repr).into(),
        })
    }

    pub fn resolve(&mut self, context: &mut AnalysisContext<'_>, self_type: &Type) -> Result<()> {
        let mut results = ResultCollector::new(context.error_level, &self.syn_repr.span());
        results.add(self.base.resolve(context));
        let type_: Type = RefType::new(self.base.type_.clone(), self.syn_repr.is_mutable()).into();
        results.add(context.equalize_types(&type_, &self.syn_repr.span(), self_type, None));
        results.into()
    }

    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        Ok(Self {
            base: Box::new(self.base.substitute_params(context)?),
            syn_repr: self.syn_repr.clone(),
        })
    }
}
