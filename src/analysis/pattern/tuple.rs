use {
    crate::{
        analysis::{function::FunctionAnalysisContext, pattern::Pattern},
        context::InterpreterContext,
        ensure,
        error::{ErrorLevel, Result},
        type_::{TupleType, Type},
    },
    indexmap::IndexMap,
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
    syn::spanned::Spanned,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TuplePattern {
    pub fields: Vec<Pattern>,
    pub syn_repr: syn::PatTuple,
}

impl TuplePattern {
    pub fn new(syn_repr: syn::PatTuple, context: &mut FunctionAnalysisContext<'_>) -> Result<Self> {
        Ok(Self {
            fields: syn_repr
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
        self_type: &Type,
    ) -> Result<()> {
        for field in &mut self.fields {
            field.resolve(context)?;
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

    pub fn substitute_params(
        &self,
        context: &InterpreterContext,
        span: &Span,
        mapping: &IndexMap<Type, Type>,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        Ok(Self {
            fields: self
                .fields
                .iter()
                .map(|field| field.substitute_params(context, span, mapping, error_level))
                .collect::<Result<Vec<_>>>()?,
            syn_repr: self.syn_repr.clone(),
        })
    }
}
