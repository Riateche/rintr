use {
    crate::{
        analysis::{LocalBindingIdent, context::AnalysisContext, pattern::Pattern},
        binding::Binding,
        context::InterpreterContext,
        error::{ErrorLevel, Result},
        execution::{ExecutionContext, MemoryRef},
        type_::Type,
        value::ValueBox,
    },
    indexmap::IndexMap,
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
    syn::spanned::Spanned,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NewBindingPattern {
    ident: LocalBindingIdent,
    // from syn_repr: by_ref, mutability
    subpattern: Option<Box<Pattern>>,
    syn_repr: syn::PatIdent,
}

impl NewBindingPattern {
    pub fn new(
        ident: LocalBindingIdent,
        subpattern: Option<Box<Pattern>>,
        syn_repr: syn::PatIdent,
    ) -> Self {
        Self {
            ident,
            subpattern,
            syn_repr,
        }
    }

    pub fn ident(&self) -> &LocalBindingIdent {
        &self.ident
    }

    pub fn subpattern(&self) -> Option<&Pattern> {
        self.subpattern.as_deref()
    }

    pub fn subpattern_mut(&mut self) -> Option<&mut Pattern> {
        self.subpattern.as_deref_mut()
    }
}

impl NewBindingPattern {
    pub fn resolve(&mut self, context: &mut AnalysisContext<'_>, self_type: &Type) -> Result<()> {
        let frame = context.binding_frames.last_mut()?;
        frame.add_binding(Binding::new(self.ident.clone()));
        let type_ = context.local_type(&self.ident)?;
        context.equalize_types(&type_, &self.syn_repr.span(), self_type, None)
    }

    pub fn match_value(
        &self,
        value: &ValueBox,
        context: &mut ExecutionContext<'_, '_>,
    ) -> Result<bool> {
        if let Some(subpattern) = &self.subpattern {
            if !subpattern.match_value(value, context)? {
                return Ok(false);
            }
        }
        // TODO: handle `ref`/`mut` and move semantics.
        context
            .frame
            .set_local(self.ident.clone(), value.clone_handle());
        Ok(true)
    }

    pub fn match_value2(
        &self,
        value: &MemoryRef,
        context: &mut ExecutionContext<'_, '_>,
    ) -> Result<bool> {
        if let Some(subpattern) = &self.subpattern {
            if !subpattern.match_value2(value, context)? {
                return Ok(false);
            }
        }
        // TODO: handle `ref`/`mut` and move semantics.
        let memory = context.frame.local_memory(&self.ident)?;
        memory.set_from(value)?;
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
            // `LocalBindingIdent` has identity semantics, so the clone keeps
            // pointing at the same binding.
            ident: self.ident.clone(),
            subpattern: self
                .subpattern
                .as_ref()
                .map(|subpattern| subpattern.substitute_params(context, span, mapping, error_level))
                .transpose()?
                .map(Box::new),
            syn_repr: self.syn_repr.clone(),
        })
    }
}
