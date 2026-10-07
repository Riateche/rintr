use {
    crate::{
        definitions::SubstitutionContext,
        error::Result,
        type_::Type,
        type_check::{LocalId, context::AnalysisContext},
    },
    derive_more::From,
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
    std::borrow::Cow,
    std::sync::Arc,
    syn::spanned::Spanned,
};

#[derive(derive_more::Debug, Clone, From, Serialize, Deserialize)]
pub enum SynLocalBindingValue {
    Path(
        #[serde(with = "serde_rc")]
        #[debug(skip)]
        Arc<syn::ExprPath>,
    ),
    Temporary(
        #[serde(with = "serde_rc")]
        #[debug(skip)]
        Arc<syn::Expr>,
    ),
    Try(
        #[serde(with = "serde_rc")]
        #[debug(skip)]
        Arc<syn::ExprTry>,
    ),
}

impl SynLocalBindingValue {
    pub fn span(&self) -> Cow<'_, Span> {
        match self {
            SynLocalBindingValue::Path(expr) => expr.span(),
            SynLocalBindingValue::Temporary(expr) => expr.span(),
            SynLocalBindingValue::Try(expr) => expr.span(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LocalBindingValueExpression {
    pub binding_ident: LocalId,
    pub syn_repr: SynLocalBindingValue,
}

impl LocalBindingValueExpression {
    pub fn resolve(&mut self, context: &mut AnalysisContext<'_>, self_type: &Type) -> Result<()> {
        let type_ = context.local_type(&self.binding_ident)?;
        context.equalize_types(&type_, &self.syn_repr.span(), self_type, None)
    }

    pub fn substitute_params(&self, _context: SubstitutionContext<'_>) -> Result<Self> {
        // The binding's type lives in `FunctionAnalysisContext::locals`, not here, and
        // `LocalBindingIdent` has identity semantics, so there is nothing to substitute.
        Ok(self.clone())
    }
}
