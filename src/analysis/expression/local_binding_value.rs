use {
    crate::{
        analysis::{LocalBindingIdent, context::AnalysisContext},
        context::InterpreterContext,
        error::{ErrorLevel, Result},
        execution::{ExecutionContext, ExpressionOutput},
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
pub enum SynLocalBindingValue {
    Path(syn::ExprPath),
    Temporary(syn::Expr),
}

impl SynLocalBindingValue {
    pub fn span(&self) -> Cow<'_, Span> {
        match self {
            SynLocalBindingValue::Path(expr) => expr.span(),
            SynLocalBindingValue::Temporary(expr) => expr.span(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LocalBindingValueExpression {
    pub binding_ident: LocalBindingIdent,
    pub syn_repr: SynLocalBindingValue,
}

impl LocalBindingValueExpression {
    pub fn resolve(&mut self, context: &mut AnalysisContext<'_>, self_type: &Type) -> Result<()> {
        let type_ = context.local_type(&self.binding_ident)?;
        context.equalize_types(&type_, &self.syn_repr.span(), self_type, None)
    }

    pub fn execute(&self, context: &mut ExecutionContext<'_, '_>) -> Result<ExpressionOutput> {
        context
            .frame
            .local_memory(&self.binding_ident)
            .map(ExpressionOutput::Value)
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
