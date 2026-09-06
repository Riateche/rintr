use {
    crate::{
        definitions::ConstDefinition,
        error::{ErrorLevel, Result},
        packages::Definitions,
        type_::Type,
        type_check::context::AnalysisContext,
    },
    indexmap::IndexMap,
    proc_macro2::Span,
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
        self.definition = self.definition.substitute_params(
            context.interpreter,
            &self.syn_repr.span(),
            context.current_type_substitutions,
            None,
            context.error_level,
        )?;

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
        span: &Span,
        mapping: &IndexMap<Type, Type>,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        Ok(Self {
            definition: self.definition.substitute_params(
                context,
                span,
                mapping,
                None,
                error_level,
            )?,
            syn_repr: self.syn_repr.clone(),
        })
    }
}
