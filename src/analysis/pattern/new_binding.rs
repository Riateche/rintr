use {
    crate::{
        analysis::{LocalBindingIdent, function::FunctionAnalysisContext, pattern::Pattern},
        binding::Binding,
        error::Result,
        type_::Type,
        value::ValueBox,
    },
    syn::spanned::Spanned,
};

#[derive(Debug, Clone)]
pub struct NewBindingPattern {
    pub ident: LocalBindingIdent,
    // from syn_repr: by_ref, mutability
    pub subpattern: Option<Box<Pattern>>,
    pub syn_repr: syn::PatIdent,
}

impl NewBindingPattern {
    pub fn resolve(
        &mut self,
        context: &mut FunctionAnalysisContext<'_>,
        self_type: &Type,
    ) -> Result<()> {
        let frame = context.binding_frames.last_mut()?;
        frame.add_binding(Binding::new(self.ident.clone(), ValueBox::unit()));
        let type_ = context.local_type(&self.ident)?;
        context.equalize_types(&type_, &self.syn_repr.span(), self_type, None)
    }
}
