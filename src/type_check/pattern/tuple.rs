use {
    crate::{
        definitions::SubstitutionContext,
        error::{Context, ErrorLevel, Result},
        execution::{ExecutionContext, MemoryRef, Place, Projection},
        type_::Type,
        type_check::{context::AnalysisContext, pattern::Pattern},
    },
    serde::{Deserialize, Serialize},
    std::sync::Arc,
};

#[derive(derive_more::Debug, Clone, Serialize, Deserialize)]
pub struct TuplePattern {
    pub fields: Vec<Pattern>,
    #[serde(with = "serde_rc")]
    #[debug(skip)]
    pub syn_repr: Arc<syn::PatTuple>,
}

impl TuplePattern {
    pub fn new(syn_repr: syn::PatTuple, context: &mut AnalysisContext<'_>) -> Result<Self> {
        Ok(Self {
            fields: syn_repr
                .elems
                .iter()
                .cloned()
                .map(|p| Pattern::new(p, context))
                .collect::<Result<Vec<_>>>()?,
            syn_repr: Arc::new(syn_repr),
        })
    }

    pub fn match_value(
        &self,
        type_: &Type,
        place: &Place,
        value: &MemoryRef,
        context: &mut ExecutionContext<'_, '_>,
    ) -> Result<bool> {
        let layout = type_.memory_layout(context.definitions)?;
        let fields_layout = layout
            .kind
            .as_struct_or_tuple()
            .context(ErrorLevel::Detailed, "tuple memory layout kind mismatch")?;
        for (index, (field, field_layout)) in
            self.fields.iter().zip(&fields_layout.fields).enumerate()
        {
            let size = field_layout
                .layout
                .size
                .context(ErrorLevel::Detailed, "unsized field in tuple pattern")?;
            let field_value = value.slice(field_layout.offset..field_layout.offset + size)?;
            let field_place = place
                .clone()
                .project(Projection::Field { index, name: None });
            if !field.match_value(&field_place, &field_value, &field.type_, context)? {
                return Ok(false);
            }
        }

        Ok(true)
    }

    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        Ok(Self {
            fields: self
                .fields
                .iter()
                .map(|field| field.substitute_params(context))
                .collect::<Result<Vec<_>>>()?,
            syn_repr: self.syn_repr.clone(),
        })
    }
}
