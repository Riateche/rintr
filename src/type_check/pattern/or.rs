use {
    crate::{
        definitions::SubstitutionContext,
        error::Result,
        execution::{ExecutionContext, MemoryRef, Place},
        type_::Type,
        type_check::{
            context::AnalysisContext,
            pattern::{BindingMode, Pattern},
        },
    },
    serde::{Deserialize, Serialize},
    std::sync::Arc,
    syn::spanned::Spanned,
};

#[derive(derive_more::Debug, Clone, Serialize, Deserialize)]
pub struct OrPattern {
    pub cases: Vec<Pattern>,
    #[serde(with = "serde_rc")]
    #[debug(skip)]
    pub syn_repr: Arc<syn::PatOr>,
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
            syn_repr: Arc::new(syn_repr),
        })
    }

    pub fn resolve(
        &mut self,
        context: &mut AnalysisContext<'_>,
        self_type: &Type,
        mode: Option<BindingMode>,
    ) -> Result<()> {
        for case in &mut self.cases {
            case.resolve(context, mode)?;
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
        value_type: &Type,
        context: &mut ExecutionContext<'_, '_>,
    ) -> Result<bool> {
        for case in &self.cases {
            if case.match_value(place, value, value_type, context)? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        Ok(Self {
            cases: self
                .cases
                .iter()
                .map(|case| case.substitute_params(context))
                .collect::<Result<Vec<_>>>()?,
            syn_repr: self.syn_repr.clone(),
        })
    }
}
