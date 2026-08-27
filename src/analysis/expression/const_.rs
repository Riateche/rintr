use {
    crate::{
        analysis::context::AnalysisContext,
        context::InterpreterContext,
        definitions::ConstDefinition,
        error::{ErrorLevel, Result},
        execution::{
            ExecutionContext, ExpressionOutput, ExpressionOutput2, evaluate_const, evaluate_const2,
        },
        type_::Type,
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

    pub fn execute(&self, context: &mut ExecutionContext<'_, '_>) -> Result<ExpressionOutput> {
        let value = evaluate_const(context, &self.definition, &self.syn_repr.span())?;
        Ok(ExpressionOutput::Value(value))
    }

    pub fn execute2(&self, context: &mut ExecutionContext<'_, '_>) -> Result<ExpressionOutput2> {
        let value = evaluate_const2(
            context,
            &self.definition,
            &context.self_stack_memory()?,
            &self.syn_repr.span(),
        )?;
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
