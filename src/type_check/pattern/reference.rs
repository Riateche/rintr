use {
    crate::{
        definitions::SubstitutionContext,
        error::Result,
        execution::{ExecutionContext, MemoryRef, Place},
        type_::{RefType, Type},
        type_check::{
            context::AnalysisContext,
            pattern::{BindingMode, Pattern, dereference},
        },
    },
    serde::{Deserialize, Serialize},
    std::sync::Arc,
    syn::spanned::Spanned,
};

#[derive(derive_more::Debug, Clone, Serialize, Deserialize)]
pub struct ReferencePattern {
    // from syn_repr: mutability
    pub inner: Box<Pattern>,
    #[serde(with = "serde_rc")]
    #[debug(skip)]
    pub syn_repr: Arc<syn::PatReference>,
}

impl ReferencePattern {
    pub fn new(syn_repr: syn::PatReference, context: &mut AnalysisContext<'_>) -> Result<Self> {
        Ok(Self {
            inner: Box::new(Pattern::new((*syn_repr.pat).clone(), context)?),
            syn_repr: Arc::new(syn_repr),
        })
    }

    pub fn resolve(&mut self, context: &mut AnalysisContext<'_>, self_type: &Type) -> Result<()> {
        // `&p` is where matching by reference stops: `p` gets the referent itself, and a
        // binding in it takes its value.
        self.inner.resolve(context, Some(BindingMode::Move))?;
        let expected_type: Type =
            RefType::new(self.inner.type_.clone(), self.syn_repr.mutability.is_some()).into();
        context.equalize_types(&expected_type, &self.syn_repr.span(), self_type, None)
    }

    pub fn match_value(
        &self,
        place: &Place,
        value: &MemoryRef,
        value_type: &Type,
        context: &mut ExecutionContext<'_, '_>,
    ) -> Result<bool> {
        let (place, value, value_type) = dereference(place, value, value_type, context)?;
        self.inner.match_value(&place, &value, &value_type, context)
    }

    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        Ok(Self {
            inner: Box::new(self.inner.substitute_params(context)?),
            syn_repr: self.syn_repr.clone(),
        })
    }
}
