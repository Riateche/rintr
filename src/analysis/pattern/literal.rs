use {
    crate::{
        analysis::{LocalBindingIdent, context::AnalysisContext, literal::Literal},
        error::{ErrorLevel, Result},
        execution::{ExecutionContext, MemoryRef},
        scopes::Definitions,
        type_::Type,
    },
    indexmap::IndexMap,
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
    syn::spanned::Spanned,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LiteralPattern {
    pub literal: Literal,
    pub syn_repr: syn::PatLit,
    /// The local holding the value to compare against, once lowering has materialized it.
    ///
    /// `None` in an analysed body, `Some` in a lowered one -- lowering emits the assignment
    /// that fills it, so matching is a comparison rather than a materialization.
    pub value: Option<LocalBindingIdent>,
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
        self.literal.type_ = self.literal.type_.substitute_params(
            context.interpreter,
            &self.syn_repr.span(),
            context.current_type_substitutions,
            context.error_level,
        )?;
        // TODO: validate type after substitution
        context.equalize_types(&self.literal.type_, &self.syn_repr.span(), self_type, None)
    }

    pub fn match_value(
        &self,
        value: &MemoryRef,
        context: &mut ExecutionContext<'_, '_>,
    ) -> Result<bool> {
        let expected = match &self.value {
            Some(local) => context.frame.local_memory(local)?,
            // The analysed body has nowhere to put it, so materialize into scratch space.
            None => {
                let memory = context.self_stack_memory()?;
                self.literal.value(&memory, context.error_level)?
            }
        };
        expected.data_equals(value)
    }

    pub fn substitute_params(
        &self,
        context: Definitions<'_>,
        span: &Span,
        mapping: &IndexMap<Type, Type>,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        Ok(Self {
            literal: self
                .literal
                .substitute_params(context, span, mapping, error_level)?,
            syn_repr: self.syn_repr.clone(),
            value: self.value.clone(),
        })
    }
}
