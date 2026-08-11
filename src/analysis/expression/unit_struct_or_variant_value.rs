use {
    crate::{
        analysis::{StructOrVariantDefinition, function::FunctionAnalysisContext},
        error::Result,
        type_::Type,
    },
    syn::spanned::Spanned,
};

#[derive(Debug, Clone)]
pub struct UnitStructOrVariantValueExpression {
    pub definition: StructOrVariantDefinition,
    pub syn_repr: syn::ExprPath,
}

impl UnitStructOrVariantValueExpression {
    pub fn resolve(
        &mut self,
        context: &mut FunctionAnalysisContext<'_>,
        self_type: &Type,
    ) -> Result<()> {
        self.definition = self.definition.substitute_params(
            context.interpreter,
            &self.syn_repr.span(),
            context.current_type_substitutions,
            context.error_level,
        )?;

        context.equalize_types(
            self_type,
            &self.syn_repr.span(),
            &self.definition.as_type(),
            None,
        )
    }
}
