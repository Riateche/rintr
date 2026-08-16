use {
    crate::{
        analysis::StructOrVariantDefinition as Definition,
        analysis::{StructOrVariantDefinition, context::AnalysisContext},
        context::InterpreterContext,
        error::{ErrorLevel, Result},
        execution::ExecutionContext,
        execution::ExpressionOutput,
        type_::Type,
        value::{EnumValue, FieldsValueKind, StructValue, ValueBox},
    },
    indexmap::IndexMap,
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
    syn::spanned::Spanned,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UnitStructOrVariantValueExpression {
    pub definition: StructOrVariantDefinition,
    pub syn_repr: syn::ExprPath,
}

impl UnitStructOrVariantValueExpression {
    pub fn resolve(&mut self, context: &mut AnalysisContext<'_>, self_type: &Type) -> Result<()> {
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

    pub fn execute(&self, _context: &mut ExecutionContext<'_, '_>) -> Result<ExpressionOutput> {
        let value = match &self.definition {
            Definition::Struct(definition) => ValueBox::new(StructValue::new_validated(
                definition.clone(),
                FieldsValueKind::Unit,
            )),
            Definition::Variant(definition) => ValueBox::new(EnumValue::new_validated(
                definition.clone(),
                FieldsValueKind::Unit,
            )),
        };
        Ok(ExpressionOutput::Value(value))
    }

    pub fn substitute_params(
        &self,
        context: &InterpreterContext,
        span: &Span,
        mapping: &IndexMap<Type, Type>,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        Ok(Self {
            definition: self
                .definition
                .substitute_params(context, span, mapping, error_level)?,
            syn_repr: self.syn_repr.clone(),
        })
    }
}
