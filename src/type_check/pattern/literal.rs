use {
    crate::{
        definitions::ParamMapping,
        error::{Context, ErrorLevel, Result, WithErrSpan},
        execution::{ExecutionContext, MemoryRef},
        packages::Definitions,
        type_::Type,
        type_check::{LocalId, context::AnalysisContext, literal::Literal},
    },
    serde::{Deserialize, Serialize},
    syn::spanned::Spanned,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LiteralPattern {
    pub literal: Literal,
    pub syn_repr: syn::PatLit,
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
            syn_repr,
            value: None,
        })
    }

    pub fn resolve(&mut self, context: &mut AnalysisContext<'_>, self_type: &Type) -> Result<()> {
        self.literal.type_ = self
            .literal
            .type_
            .substitute_params(
                context.interpreter,
                context.current_type_substitutions,
                context.error_level,
            )
            .or_err_span(&self.syn_repr.span())?;
        // TODO: validate type after substitution
        context.equalize_types(&self.literal.type_, &self.syn_repr.span(), self_type, None)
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

    pub fn substitute_params(
        &self,
        context: Definitions<'_>,
        mapping: &ParamMapping,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        Ok(Self {
            literal: self
                .literal
                .substitute_params(context, mapping, error_level)?,
            syn_repr: self.syn_repr.clone(),
            value: self.value.clone(),
        })
    }
}
