use {
    crate::{
        analysis::{LocalBindingIdent, context::AnalysisContext},
        context::InterpreterContext,
        error::{ErrorLevel, Result},
        execution::{ExecutionContext, ExpressionOutput, ExpressionOutput2},
        type_::Type,
    },
    indexmap::IndexMap,
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
    syn::spanned::Spanned,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LocalBindingValueExpression {
    pub binding_ident: LocalBindingIdent,
    pub syn_repr: syn::ExprPath,
}

impl LocalBindingValueExpression {
    pub fn resolve(&mut self, context: &mut AnalysisContext<'_>, self_type: &Type) -> Result<()> {
        let type_ = context.local_type(&self.binding_ident)?;
        context.equalize_types(&type_, &self.syn_repr.span(), self_type, None)
    }

    pub fn execute(&self, context: &mut ExecutionContext<'_, '_>) -> Result<ExpressionOutput> {
        // TODO: handle place expressions and move semantics.
        let value = context.frame.local(&self.binding_ident)?.clone_handle();
        Ok(ExpressionOutput::Value(value))
    }

    pub fn execute2(&self, context: &mut ExecutionContext<'_, '_>) -> Result<ExpressionOutput2> {
        context
            .frame
            .local_memory(&self.binding_ident)
            .map(ExpressionOutput2::Value)
    }

    pub fn substitute_params(
        &self,
        _context: &InterpreterContext,
        _span: &Span,
        _mapping: &IndexMap<Type, Type>,
        _error_level: ErrorLevel,
    ) -> Result<Self> {
        // The binding's type lives in `FunctionAnalysisContext::locals`, not here, and
        // `LocalBindingIdent` has identity semantics, so there is nothing to substitute.
        Ok(self.clone())
    }
}
