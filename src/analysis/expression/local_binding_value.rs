use {
    crate::{
        analysis::{LocalBindingIdent, function::FunctionAnalysisContext},
        error::Result,
        type_::Type,
    },
    syn::spanned::Spanned,
};

#[derive(Debug, Clone)]
pub struct LocalBindingValueExpression {
    pub binding_ident: LocalBindingIdent,
    pub syn_repr: syn::ExprPath,
}

impl LocalBindingValueExpression {
    pub fn resolve(
        &mut self,
        context: &mut FunctionAnalysisContext<'_>,
        self_type: &Type,
    ) -> Result<()> {
        let type_ = context.local_type(&self.binding_ident)?;
        context.equalize_types(&type_, &self.syn_repr.span(), self_type, None)
    }
}
