use {
    crate::{
        definitions::SubstitutionContext,
        error::{Context, Result},
        execution::{ExecutionContext, MemoryRef},
        type_check::{LocalId, context::AnalysisContext, literal::Literal},
    },
    serde::{Deserialize, Serialize},
    std::sync::Arc,
};

#[derive(derive_more::Debug, Clone, Serialize, Deserialize)]
pub struct LiteralPattern {
    pub literal: Literal,
    #[serde(with = "serde_rc")]
    #[debug(skip)]
    pub syn_repr: Arc<syn::PatLit>,
    /// The local holding the value to compare against.
    ///
    /// Filled in by lowering, which emits the assignment that materializes it -- so matching
    /// is a comparison, and needs no scratch memory of its own. `None` only between
    /// construction and lowering.
    pub value: Option<LocalId>,
}

impl LiteralPattern {
    pub fn new(syn_repr: syn::PatLit, context: &mut AnalysisContext<'_>) -> Result<Self> {
        Ok(Self {
            literal: Literal::new(syn_repr.lit.clone(), context)?,
            syn_repr: Arc::new(syn_repr),
            value: None,
        })
    }

    /// Whether the literal is a reference, like `"text"`, rather than a value, like `1`.
    pub fn is_reference(&self) -> bool {
        matches!(
            self.literal.syn_repr,
            syn::Lit::Str(_) | syn::Lit::ByteStr(_) | syn::Lit::CStr(_)
        )
    }

    pub fn match_value(
        &self,
        value: &MemoryRef,
        context: &mut ExecutionContext<'_, '_>,
    ) -> Result<bool> {
        let local = self
            .value
            .as_ref()
            .context(context.error_level, "literal pattern was not lowered")?;
        let expected = context.frame.local_memory(local)?;
        expected.data_equals(value)
    }

    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        Ok(Self {
            literal: self.literal.substitute_params(context)?,
            syn_repr: self.syn_repr.clone(),
            value: self.value.clone(),
        })
    }
}
