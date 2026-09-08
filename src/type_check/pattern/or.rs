use {
    crate::{
        error::{ErrorLevel, Result},
        execution::{ExecutionContext, MemoryRef, Place},
        packages::Definitions,
        type_::Type,
        type_check::{context::AnalysisContext, pattern::Pattern},
    },
    indexmap::IndexMap,
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
    syn::spanned::Spanned,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OrPattern {
    pub cases: Vec<Pattern>,
    pub syn_repr: syn::PatOr,
}

impl OrPattern {
    pub fn new(syn_repr: syn::PatOr, context: &mut AnalysisContext<'_>) -> Result<Self> {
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

    pub fn resolve(&mut self, context: &mut AnalysisContext<'_>, self_type: &Type) -> Result<()> {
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

    pub fn match_value(
        &self,
        place: &Place,
        value: &MemoryRef,
        context: &mut ExecutionContext<'_, '_>,
    ) -> Result<bool> {
        for case in &self.cases {
            if case.match_value(place, value, context)? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    pub fn substitute_params(
        &self,
        context: Definitions<'_>,
        span: &Span,
        mapping: &IndexMap<Type, Type>,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        Ok(Self {
            cases: self
                .cases
                .iter()
                .map(|case| case.substitute_params(context, span, mapping, error_level))
                .collect::<Result<Vec<_>>>()?,
            syn_repr: self.syn_repr.clone(),
        })
    }
}
