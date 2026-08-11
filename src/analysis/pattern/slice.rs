use {
    crate::{
        analysis::{function::FunctionAnalysisContext, pattern::Pattern},
        context::InterpreterContext,
        error::{ErrorLevel, Result},
        type_::Type,
    },
    indexmap::IndexMap,
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
};

#[derive(Debug, Clone, Serialize, Deserialize)]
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

    pub fn substitute_params(
        &self,
        context: &InterpreterContext,
        span: &Span,
        mapping: &IndexMap<Type, Type>,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        Ok(Self {
            elements: self
                .elements
                .iter()
                .map(|element| element.substitute_params(context, span, mapping, error_level))
                .collect::<Result<Vec<_>>>()?,
            syn_repr: self.syn_repr.clone(),
        })
    }
}
