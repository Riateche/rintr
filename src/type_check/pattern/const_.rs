use {
    crate::{
        definitions::{ConstDefinition, SubstitutionContext},
        error::{Context, Result, WithErrSpan},
        execution::{ExecutionContext, MemoryRef},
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
pub enum SynPatIdentOrPath {
    Ident(
        #[serde(with = "serde_rc")]
        #[debug(skip)]
        Arc<syn::PatIdent>,
    ),
    Path(
        #[serde(with = "serde_rc")]
        #[debug(skip)]
        Arc<syn::PatPath>,
    ),
}

impl SynPatIdentOrPath {
    pub fn span(&self) -> Cow<'_, Span> {
        match self {
            SynPatIdentOrPath::Ident(pat_ident) => pat_ident.span(),
            SynPatIdentOrPath::Path(expr_path) => expr_path.span(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConstPattern {
    // NOTE: const patterns cannot depend on type parameters,
    // so we should always be able to resolve it to a concrete const
    // item or trait impl const.
    pub const_definition: ConstDefinition,
    pub syn_repr: SynPatIdentOrPath,
    /// The local holding the value to compare against, once lowering has materialized it.
    /// See [`LiteralPattern::value`](super::literal::LiteralPattern::value).
    pub value: Option<LocalId>,
}

impl ConstPattern {
    pub fn resolve(&mut self, context: &mut AnalysisContext<'_>, self_type: &Type) -> Result<()> {
        self.const_definition = self
            .const_definition
            .substitute_params(context.substitution(context.current_type_substitutions))
            .or_err_span(&self.syn_repr.span())?;
        context.equalize_types(
            self.const_definition.type_(),
            &self.syn_repr.span(),
            self_type,
            None,
        )
    }

    /// TODO: compare field by field instead of byte for byte.
    ///
    /// A whole-value comparison reads every byte, so a const of a type with padding -- a
    /// padded struct, or an enum whose variant is smaller than the enum -- reports an
    /// uninitialized read rather than matching. Only a structural walk can skip the bytes
    /// that hold no value.
    pub fn match_value(
        &self,
        value: &MemoryRef,
        context: &mut ExecutionContext<'_, '_>,
    ) -> Result<bool> {
        let local = self
            .value
            .as_ref()
            .context(context.error_level, "const pattern was not lowered")?;
        let expected = context.frame.local_memory(local)?;
        expected.data_equals(value)
    }

    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        Ok(Self {
            const_definition: self.const_definition.substitute_params(context)?,
            syn_repr: self.syn_repr.clone(),
            value: self.value.clone(),
        })
    }
}
