use crate::{
    analysis::{function::FunctionAnalysisContext, pattern::Pattern},
    error::Result,
    type_::Type,
};

#[derive(Debug, Clone)]
pub struct SlicePattern {
    pub elements: Vec<Pattern>,
    pub syn_repr: syn::PatSlice,
}

impl SlicePattern {
    pub fn new(syn_repr: syn::PatSlice, context: &mut FunctionAnalysisContext<'_>) -> Result<Self> {
        Ok(Self {
            elements: syn_repr
                .elems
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
        _self_type: &Type,
    ) -> Result<()> {
        for element in &mut self.elements {
            element.resolve(context)?;
        }
        // TODO: array type inference
        Ok(())
    }
}
