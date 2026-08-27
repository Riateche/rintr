use {
    crate::{
        analysis::{context::AnalysisContext, pattern::Pattern},
        context::InterpreterContext,
        ensure,
        error::{Context, ErrorLevel, Result},
        execution::{ExecutionContext, MemoryRef},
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
    pub fn new(syn_repr: syn::PatTuple, context: &mut AnalysisContext<'_>) -> Result<Self> {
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

    pub fn resolve(&mut self, context: &mut AnalysisContext<'_>, self_type: &Type) -> Result<()> {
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

    pub fn match_value(
        &self,
        value: &crate::value::ValueBox,
        context: &mut ExecutionContext<'_, '_>,
    ) -> Result<bool> {
        let span = self.syn_repr.span();
        let fields = {
            let value = value.try_read(&span)?;
            let tuple = value
                .downcast_ref::<crate::value::TupleValue>()
                .context(context.error_level, "expected a tuple value")?;
            tuple
                .fields()
                .iter()
                .map(|field| field.clone_handle())
                .collect::<Vec<_>>()
        };
        crate::ensure!(
            fields.len() == self.fields.len(),
            context.error_level,
            "tuple pattern field count mismatch"
        );
        for (pattern, field) in self.fields.iter().zip(&fields) {
            if !pattern.match_value(field, context)? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    pub fn match_value2(
        &self,
        value: &MemoryRef,
        context: &mut ExecutionContext<'_, '_>,
    ) -> Result<bool> {
        let mut pos = 0;
        for field in &self.fields {
            let size = field
                .type_
                .byte_size(context.interpreter, &field.syn_repr.span())?;
            let field_value = value.slice(pos..pos + size)?;
            if !field.match_value2(&field_value, context)? {
                return Ok(false);
            }
            pos += size;
        }

        Ok(true)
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
