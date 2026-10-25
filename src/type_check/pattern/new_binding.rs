use {
    crate::{
        definitions::SubstitutionContext,
        error::Result,
        execution::{ExecutionContext, MemoryRef, Place},
        type_::Type,
        type_check::{Binding, LocalId, context::AnalysisContext, pattern::Pattern},
    },
    derive_more::From,
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
    std::borrow::Cow,
    std::sync::Arc,
    syn::spanned::Spanned,
};

#[derive(derive_more::Debug, Clone, From, Serialize, Deserialize)]
pub enum SynPatIdent {
    PatIdent(
        #[serde(with = "serde_rc")]
        #[debug(skip)]
        Arc<syn::PatIdent>,
    ),
    Temporary(
        #[serde(with = "serde_rc")]
        #[debug(skip)]
        Arc<syn::Expr>,
    ),
    Generated(Span),
}

impl From<syn::PatIdent> for SynPatIdent {
    fn from(value: syn::PatIdent) -> Self {
        Arc::new(value).into()
    }
}

impl SynPatIdent {
    pub fn span(&self) -> Cow<'_, Span> {
        match self {
            SynPatIdent::PatIdent(pat) => pat.span(),
            SynPatIdent::Temporary(expr) => expr.span(),
            SynPatIdent::Generated(expr) => expr.span(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NewBindingPattern {
    local_id: LocalId,
    // from syn_repr: by_ref, mutability
    subpattern: Option<Box<Pattern>>,
    syn_repr: SynPatIdent,
}

impl NewBindingPattern {
    pub fn new(
        local_id: LocalId,
        subpattern: Option<Box<Pattern>>,
        syn_repr: impl Into<SynPatIdent>,
    ) -> Self {
        Self {
            local_id,
            subpattern,
            syn_repr: syn_repr.into(),
        }
    }

    pub fn local_id(&self) -> &LocalId {
        &self.local_id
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
        frame.add_binding(Binding::new(self.local_id.clone()));
        let type_ = context.local_type(&self.local_id)?;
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
        self_type_is_copy: bool,
        place: &Place,
        source_memory: &MemoryRef,
        context: &mut ExecutionContext<'_, '_>,
    ) -> Result<bool> {
        if let Some(subpattern) = &self.subpattern {
            if !subpattern.match_value(place, source_memory, context)? {
                return Ok(false);
            }
        }
        // TODO: handle `ref`/`mut` and move semantics.
        let memory = context.frame.local_memory(&self.local_id)?;
        memory.set_from(source_memory)?;
        context.frame.set_initialized(self.local_id.clone())?;
        if !self_type_is_copy {
            context.consume_place(place, source_memory, self_type)?;
        }
        Ok(true)
    }

    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        Ok(Self {
            // `LocalBindingIdent` has identity semantics, so the clone keeps
            // pointing at the same binding.
            local_id: self.local_id.clone(),
            subpattern: self
                .subpattern
                .as_ref()
                .map(|subpattern| subpattern.substitute_params(context))
                .transpose()?
                .map(Box::new),
            syn_repr: self.syn_repr.clone(),
        })
    }
}
