use {
    crate::{
        definitions::{ConstDefinition, SubstitutionContext},
        error::{Result, WithErrSpan},
        type_::Type,
        type_check::context::AnalysisContext,
    },
    serde::{Deserialize, Serialize},
    std::sync::Arc,
    syn::spanned::Spanned,
};

#[derive(derive_more::Debug, Clone, Serialize, Deserialize)]
pub struct ConstExpression {
    pub definition: ConstDefinition,
    #[serde(with = "serde_rc")]
    #[debug(skip)]
    pub syn_repr: Arc<syn::ExprPath>,
}

impl ConstExpression {
    pub fn new(definition: ConstDefinition, syn_repr: syn::ExprPath) -> Self {
        Self {
            definition,
            syn_repr: Arc::new(syn_repr),
        }
    }

    pub fn resolve(&mut self, context: &mut AnalysisContext<'_>, self_type: &Type) -> Result<()> {
        self.definition = self
            .definition
            .substitute_params(context.substitution(context.current_type_substitutions))
            .or_err_span(&self.syn_repr.span())?;

        context.equalize_types(
            self.definition.type_(),
            &self.syn_repr.span(),
            self_type,
            None,
        )
    }

    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        Ok(Self {
            definition: self.definition.substitute_params(context)?,
            syn_repr: self.syn_repr.clone(),
        })
    }
}
