use {
    crate::{
        bail,
        definitions::SubstitutionContext,
        ensure,
        error::{Context, ErrorLevel, Result},
        execution::{ExecutionContext, MemoryRef, Place, Projection},
        type_::{TupleType, Type},
        type_check::{
            context::AnalysisContext,
            pattern::{BindingMode, Pattern, is_undetermined, pattern_form_mismatch},
        },
    },
    serde::{Deserialize, Serialize},
    std::sync::Arc,
    syn::spanned::Spanned,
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

    pub fn resolve(
        &mut self,
        context: &mut AnalysisContext<'_>,
        self_type: &Type,
        mode: Option<BindingMode>,
    ) -> Result<()> {
        if !self_type.is_tuple() && !is_undetermined(self_type) {
            bail!(pattern_form_mismatch(
                "a tuple pattern",
                self_type,
                &self.syn_repr,
                context.error_level
            ));
        }
        for field in &mut self.fields {
            field.resolve(context, mode)?;
        }

        if let Type::Tuple(tuple_type) = self_type {
            ensure!(
                tuple_type.fields().len() == self.fields.len(),
                context.error_level,
                "tuple length mismatch"
            );
            for (field_pattern, self_field_type) in self.fields.iter().zip(tuple_type.fields()) {
                context.equalize_types(
                    &field_pattern.type_,
                    &field_pattern.syn_repr.span(),
                    self_field_type,
                    Some(&self.syn_repr.span()),
                )?;
            }
        } else {
            let expected_types = self.fields.iter().map(|f| f.type_.clone()).collect();
            context.equalize_types(
                &Type::Tuple(TupleType::new(expected_types)),
                &self.syn_repr.span(),
                self_type,
                None,
            )?;
        }
        Ok(())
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
