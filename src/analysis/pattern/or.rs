use {
    crate::{
        analysis::{function::FunctionAnalysisContext, pattern::Pattern},
        error::Result,
        type_::Type,
    },
    syn::spanned::Spanned,
};

#[derive(Debug, Clone)]
pub struct OrPattern {
    pub cases: Vec<Pattern>,
    pub syn_repr: syn::PatOr,
}

impl OrPattern {
    pub fn new(syn_repr: syn::PatOr, context: &mut FunctionAnalysisContext<'_>) -> Result<Self> {
        Ok(Self {
            cases: syn_repr
                .cases
                .iter()
                .cloned()
                .map(|p| Pattern::new(p, context))
                .collect::<Result<Vec<_>>>()?,
            syn_repr,
        })
    }

    pub fn resolve(
        &mut self,
        context: &mut FunctionAnalysisContext<'_>,
        self_type: &Type,
    ) -> Result<()> {
        for case in &mut self.cases {
            case.resolve(context)?;
            context.equalize_types(
                &case.type_,
                &case.syn_repr.span(),
                self_type,
                Some(&self.syn_repr.span()),
            )?;
        }
        Ok(())
    }
}
