use {
    crate::{
        analysis::{context::AnalysisContext, pattern::Pattern},
        context::InterpreterContext,
        error::{ErrorLevel, Result},
        execution::{ExecutionContext, MemoryRef},
        type_::Type,
    },
    indexmap::IndexMap,
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
    syn::spanned::Spanned,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReferencePattern {
    // from syn_repr: mutability
    pub inner: Box<Pattern>,
    pub syn_repr: syn::PatReference,
}

impl ReferencePattern {
    pub fn new(syn_repr: syn::PatReference, context: &mut AnalysisContext<'_>) -> Result<Self> {
        Ok(Self {
            inner: Box::new(Pattern::new((*syn_repr.pat).clone(), context)?),
            syn_repr,
        })
    }

    pub fn resolve(&mut self, context: &mut AnalysisContext<'_>, self_type: &Type) -> Result<()> {
        self.inner.resolve(context)?;
        let target = Box::new(self.inner.type_.clone());
        let expected_type = if self.syn_repr.mutability.is_some() {
            Type::RefMut { target }
        } else {
            Type::Ref { target }
        };
        context.equalize_types(&expected_type, &self.syn_repr.span(), self_type, None)
    }

    pub fn match_value(
        &self,
        _value: &crate::value::ValueBox,
        context: &mut ExecutionContext<'_, '_>,
    ) -> Result<bool> {
        // A `RefValue` holds a read permit rather than the referent's `ValueBox`, so
        // there is nothing to hand to the inner pattern. The old executor did not
        // support these either.
        crate::bail!(crate::error::unsupported(
            &self.syn_repr,
            "reference pattern",
            context.error_level
        ));
    }

    pub fn match_value2(
        &self,
        _value: &MemoryRef,
        context: &mut ExecutionContext<'_, '_>,
    ) -> Result<bool> {
        // A `RefValue` holds a read permit rather than the referent's `ValueBox`, so
        // there is nothing to hand to the inner pattern. The old executor did not
        // support these either.
        crate::bail!(crate::error::unsupported(
            &self.syn_repr,
            "reference pattern",
            context.error_level
        ));
    }

    pub fn substitute_params(
        &self,
        context: &InterpreterContext,
        span: &Span,
        mapping: &IndexMap<Type, Type>,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        Ok(Self {
            inner: Box::new(
                self.inner
                    .substitute_params(context, span, mapping, error_level)?,
            ),
            syn_repr: self.syn_repr.clone(),
        })
    }
}
