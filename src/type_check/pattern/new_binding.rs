use {
    crate::{
        binding::Binding,
        error::{ErrorLevel, Result},
        execution::{ExecutionContext, MemoryRef},
        scopes::Definitions,
        type_::Type,
        type_check::{LocalId, context::AnalysisContext, pattern::Pattern},
    },
    derive_more::From,
    indexmap::IndexMap,
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
    std::borrow::Cow,
    syn::spanned::Spanned,
};

#[derive(Debug, Clone, From, Serialize, Deserialize)]
pub enum SynPatIdent {
    PatIdent(syn::PatIdent),
    Temporary(syn::Expr),
}

impl SynPatIdent {
    pub fn span(&self) -> Cow<'_, Span> {
        match self {
            SynPatIdent::PatIdent(pat) => pat.span(),
            SynPatIdent::Temporary(expr) => expr.span(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NewBindingPattern {
    ident: LocalId,
    // from syn_repr: by_ref, mutability
    subpattern: Option<Box<Pattern>>,
    syn_repr: SynPatIdent,
}

impl NewBindingPattern {
    pub fn new(
        ident: LocalId,
        subpattern: Option<Box<Pattern>>,
        syn_repr: impl Into<SynPatIdent>,
    ) -> Self {
        Self {
            ident,
            subpattern,
            syn_repr: syn_repr.into(),
        }
    }

    pub fn ident(&self) -> &LocalId {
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
        context.equalize_types(&type_, &self.syn_repr.span(), self_type, None)?;
        // `n @ subpattern` matches the same value the binding takes, so the subpattern has
        // the same type. Without this, a literal in the subpattern never gets one and an
        // unsuffixed `n @ 2` fails lowering with an unresolved inference variable.
        if let Some(subpattern) = &mut self.subpattern {
            subpattern.resolve(context)?;
            context.equalize_types(
                &subpattern.type_,
                &subpattern.syn_repr.span(),
                self_type,
                None,
            )?;
        }
        Ok(())
    }

    pub fn match_value(
        &self,
        self_type: &Type,
        value: &MemoryRef,
        context: &mut ExecutionContext<'_, '_>,
    ) -> Result<bool> {
        if let Some(subpattern) = &self.subpattern {
            if !subpattern.match_value(value, context)? {
                return Ok(false);
            }
        }
        // TODO: handle `ref`/`mut` and move semantics.
        let memory = context.frame.local_memory(&self.ident)?;
        memory.set_from(value)?;
        context.frame.set_initialized(self.ident.clone());
        if !context
            .interpreter
            .is_copy(self_type, &self.syn_repr.span())
        {
            // TODO: fetch source Place and record is as uninitialized in context
            memory.unset()?;
        }
        Ok(true)
    }

    pub fn substitute_params(
        &self,
        context: Definitions<'_>,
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
