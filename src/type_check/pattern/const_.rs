use {
    crate::{
        definitions::ConstDefinition,
        error::{Context, ErrorLevel, Result, WithErrSpan},
        execution::{ExecutionContext, MemoryRef},
        packages::Definitions,
        type_::Type,
        type_check::{LocalId, context::AnalysisContext},
    },
    derive_more::From,
    indexmap::IndexMap,
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
    std::borrow::Cow,
    syn::spanned::Spanned,
};

#[derive(Debug, Clone, From, Serialize, Deserialize)]
pub enum SynPatIdentOrPath {
    Ident(syn::PatIdent),
    Path(syn::PatPath),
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
            .substitute_params(
                context.interpreter,
                context.current_type_substitutions,
                None,
                context.error_level,
            )
            .or_err_span(&self.syn_repr.span())?;
        context.equalize_types(
            self.const_definition.type_(),
            &self.syn_repr.span(),
            self_type,
            None,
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
            .context(context.error_level, "const pattern was not lowered")?;
        let expected = context.frame.local_memory(local)?;
        expected.data_equals(value)
    }

    pub fn substitute_params(
        &self,
        context: Definitions<'_>,
        mapping: &IndexMap<Type, Type>,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        Ok(Self {
            const_definition: self.const_definition.substitute_params(
                context,
                mapping,
                None,
                error_level,
            )?,
            syn_repr: self.syn_repr.clone(),
            value: self.value.clone(),
        })
    }
}
