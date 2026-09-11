use {
    crate::{
        definitions::ConstDefinition,
        error::{ErrorLevel, Result, WithErrSpan},
        packages::Definitions,
        type_::Type,
        type_check::context::AnalysisContext,
    },
    indexmap::IndexMap,
    serde::{Deserialize, Serialize},
    syn::spanned::Spanned,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConstExpression {
    pub definition: ConstDefinition,
    pub syn_repr: syn::ExprPath,
}

impl ConstExpression {
    pub fn new(definition: ConstDefinition, syn_repr: syn::ExprPath) -> Self {
        Self {
            definition,
            syn_repr,
        }
    }

    pub fn resolve(&mut self, context: &mut AnalysisContext<'_>, self_type: &Type) -> Result<()> {
        self.definition = self
            .definition
            .substitute_params(
                context.interpreter,
                context.current_type_substitutions,
                None,
                context.error_level,
            )
            .or_err_span(&self.syn_repr.span())?;

        context.equalize_types(
            self.definition.type_(),
            &self.syn_repr.span(),
            self_type,
            None,
        )
    }

    pub fn substitute_params(
        &self,
        context: Definitions<'_>,
        mapping: &IndexMap<Type, Type>,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        Ok(Self {
            definition: self
                .definition
                .substitute_params(context, mapping, None, error_level)?,
            syn_repr: self.syn_repr.clone(),
        })
    }
}
