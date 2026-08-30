use {
    crate::{
        analysis::{LocalBindingIdent, context::AnalysisContext},
        definitions::ConstDefinition,
        error::{ErrorLevel, Result},
        execution::{ExecutionContext, MemoryRef, evaluate_const},
        scopes::Definitions,
        type_::Type,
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
    pub value: Option<LocalBindingIdent>,
}

impl ConstPattern {
    pub fn resolve(&mut self, context: &mut AnalysisContext<'_>, self_type: &Type) -> Result<()> {
        self.const_definition = self.const_definition.substitute_params(
            context.interpreter,
            &self.syn_repr.span(),
            context.current_type_substitutions,
            None,
            context.error_level,
        )?;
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
        let expected = match &self.value {
            Some(local) => context.frame.local_memory(local)?,
            // The analysed body has nowhere to put it, so evaluate into scratch space.
            None => {
                let span = self.syn_repr.span();
                let memory = context.self_stack_memory()?;
                evaluate_const(context, &self.const_definition, &memory, &span)?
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
            const_definition: self.const_definition.substitute_params(
                context,
                span,
                mapping,
                None,
                error_level,
            )?,
            syn_repr: self.syn_repr.clone(),
            value: self.value.clone(),
        })
    }
}
