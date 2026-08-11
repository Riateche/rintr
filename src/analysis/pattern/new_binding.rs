use {
    crate::{
        analysis::{LocalBindingIdent, function::FunctionAnalysisContext, pattern::Pattern},
        binding::Binding,
        context::InterpreterContext,
        error::{ErrorLevel, Result},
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
    pub ident: LocalBindingIdent,
    // from syn_repr: by_ref, mutability
    pub subpattern: Option<Box<Pattern>>,
    pub syn_repr: syn::PatIdent,
}

impl NewBindingPattern {
    pub fn resolve(
        &mut self,
        context: &mut FunctionAnalysisContext<'_>,
        self_type: &Type,
    ) -> Result<()> {
        let frame = context.binding_frames.last_mut()?;
        frame.add_binding(Binding::new(self.ident.clone(), ValueBox::unit()));
        let type_ = context.local_type(&self.ident)?;
        context.equalize_types(&type_, &self.syn_repr.span(), self_type, None)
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
