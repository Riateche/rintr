use {
    crate::{
        analysis::{function::FunctionAnalysisContext, pattern::Pattern},
        error::Result,
        type_::Type,
    },
    syn::spanned::Spanned,
};

#[derive(Debug, Clone)]
pub struct ReferencePattern {
    // from syn_repr: mutability
    pub inner: Box<Pattern>,
    pub syn_repr: syn::PatReference,
}

impl ReferencePattern {
    pub fn new(
        syn_repr: syn::PatReference,
        context: &mut FunctionAnalysisContext<'_>,
    ) -> Result<Self> {
        Ok(Self {
            inner: Box::new(Pattern::new((*syn_repr.pat).clone(), context)?),
            syn_repr,
        })
    }

    pub fn resolve(
        &mut self,
        context: &mut FunctionAnalysisContext<'_>,
        self_type: &Type,
    ) -> Result<()> {
        self.inner.resolve(context)?;
        let target = Box::new(self.inner.type_.clone());
        let expected_type = if self.syn_repr.mutability.is_some() {
            Type::RefMut { target }
        } else {
            Type::Ref { target }
        };
        context.equalize_types(&expected_type, &self.syn_repr.span(), self_type, None)
    }
}
