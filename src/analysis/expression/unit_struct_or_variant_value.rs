use {
    crate::{
        analysis::context::AnalysisContext,
        context::InterpreterContext,
        definitions::StructOrVariantDefinition,
        error::{ErrorLevel, Result},
        execution::{ExecutionContext, ExpressionOutput, ExpressionOutput2, MemoryRef},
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
            StructOrVariantDefinition::Struct(definition) => ValueBox::new(
                StructValue::new_validated(definition.clone(), FieldsValueKind::Unit),
            ),
            StructOrVariantDefinition::Variant(definition) => ValueBox::new(
                EnumValue::new_validated(definition.clone(), FieldsValueKind::Unit),
            ),
        };
        Ok(ExpressionOutput::Value(value))
    }

    pub fn execute2(&self, context: &mut ExecutionContext<'_, '_>) -> Result<ExpressionOutput2> {
        let value = match &self.definition {
            StructOrVariantDefinition::Struct(_) => MemoryRef::empty(),
            StructOrVariantDefinition::Variant(definition) => {
                if definition.enum_().has_discriminant_bytes() {
                    let output = context.self_stack_memory()?;
                    let size = definition.enum_().discriminant_type().byte_size();
                    output
                        .slice(..size)?
                        .store_value(&definition.discriminant())?;
                    output.slice(size..)?.fill(0)?;
                    output
                } else {
                    MemoryRef::empty()
                }
            }
        };
        Ok(ExpressionOutput2::Value(value))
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
