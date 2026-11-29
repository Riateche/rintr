use {
    crate::{
        definitions::SubstitutionContext,
        error::{Context, ErrorLevel, Result, WithErrSpan, unsupported_spanless},
        execution::{ExecutionContext, MemoryRef, Place, Projection},
        type_::{RefType, Type},
        type_check::{
            Binding, LocalId,
            context::AnalysisContext,
            pattern::{BindingMode, Pattern},
        },
    },
    derive_more::From,
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
    std::borrow::Cow,
    std::ops::Range,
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

    /// The binding mode the binding spells out, if it does: `ref x` and `ref mut x` borrow,
    /// and `mut x` takes the value. A plain `x` leaves it to the default binding mode.
    pub fn explicit_mode(&self) -> Option<BindingMode> {
        match self {
            SynPatIdent::PatIdent(pat) => match (&pat.by_ref, &pat.mutability) {
                (Some(_), Some(_)) => Some(BindingMode::RefMut),
                (Some(_), None) => Some(BindingMode::Ref),
                (None, Some(_)) => Some(BindingMode::Move),
                (None, None) => None,
            },
            SynPatIdent::Temporary(_) | SynPatIdent::Generated(_) => None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NewBindingPattern {
    local_id: LocalId,
    // from syn_repr: by_ref, mutability
    subpattern: Option<Box<Pattern>>,
    /// How the binding takes its value: what it spells out, or else the default binding
    /// mode where it stands. `None` until analysis has decided the latter.
    mode: Option<BindingMode>,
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
            mode: None,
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

    /// Record the binding mode that was decided for this binding.
    pub(super) fn set_mode(&mut self, mode: BindingMode) {
        self.mode = Some(mode);
    }

    /// How the binding takes its value under the default binding mode `default`.
    /// `None` if that depends on a default mode that is not decided yet.
    pub fn mode_under(&self, default: Option<BindingMode>) -> Option<BindingMode> {
        self.syn_repr.explicit_mode().or(default)
    }

    /// How the binding takes its value. Before analysis has decided, this is what the
    /// binding spells out, and by value if it spells out nothing.
    fn mode(&self) -> BindingMode {
        self.mode_under(self.mode).unwrap_or(BindingMode::Move)
    }

    /// `Some(is_mutable)` for a binding that borrows the value it matches -- `ref`,
    /// `ref mut`, or a plain binding behind a reference the pattern looked through --
    /// and `None` for one that takes the value itself.
    pub fn by_ref_mutability(&self) -> Option<bool> {
        self.mode().by_ref_mutability()
    }

    pub fn is_by_ref(&self) -> bool {
        self.by_ref_mutability().is_some()
    }

    /// The type of the local this binding introduces, given the type of the value it
    /// matches: a reference to that value for `ref` and `ref mut`, the value itself
    /// otherwise.
    pub fn local_type(&self, matched_type: &Type) -> Type {
        match self.by_ref_mutability() {
            Some(is_mutable) => RefType::new(matched_type.clone(), is_mutable).into(),
            None => matched_type.clone(),
        }
    }
}

impl NewBindingPattern {
    pub fn resolve(
        &mut self,
        context: &mut AnalysisContext<'_>,
        self_type: &Type,
        mode: Option<BindingMode>,
    ) -> Result<()> {
        let frame = context.binding_frames.last_mut()?;
        frame.add_binding(Binding::new(self.local_id.clone()));
        // Whether the local is the value or a reference to it is not known before the
        // mode is, so its type waits for that.
        self.mode = self.mode_under(mode);
        if self.mode.is_some() {
            let type_ = context.local_type(&self.local_id)?;
            let expected_type = self.local_type(self_type);
            context.equalize_types(&type_, &self.syn_repr.span(), &expected_type, None)?;
        }
        // `n @ subpattern` matches the same value the binding takes, so the subpattern has
        // the same type. Without this, a literal in the subpattern never gets one and an
        // unsuffixed `n @ 2` fails lowering with an unresolved inference variable.
        if let Some(subpattern) = &mut self.subpattern {
            subpattern.resolve(context, mode)?;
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
        source_type: &Type,
        context: &mut ExecutionContext<'_, '_>,
    ) -> Result<bool> {
        if let Some(subpattern) = &self.subpattern {
            // `name @ subpattern` matches the same value, so it gets the same type.
            if !subpattern.match_value(place, source_memory, source_type, context)? {
                return Ok(false);
            }
        }
        let memory = context.frame.local_memory(&self.local_id)?;
        if self.is_by_ref() {
            // Borrows the matched value in place, like `Rvalue::Ref`, so nothing is moved.
            let word = size_of::<usize>();
            if self_type.is_unsized() {
                // A reference to a slice carries its length, which is in the type the
                // slice's place resolved to.
                let source_array_len = source_type
                    .as_array()
                    .and_then(|array| array.length_value());
                if let (Type::Slice(_), Some(length)) = (self_type, source_array_len) {
                    memory.slice(word..2 * word)?.store_value(&length)?;
                } else {
                    return Err(unsupported_spanless(
                        "`ref` binding to an unsized value",
                        ErrorLevel::Detailed,
                    ))
                    .with_err_span(&self.syn_repr.span());
                }
            }
            // Never null, like any reference: see `Rvalue::Ref`.
            let address = match source_memory.addr() {
                0 => source_type.memory_layout(context.definitions)?.alignment,
                address => address,
            };
            memory.slice(..word)?.store_value(&address)?;
            context.frame.set_initialized(self.local_id.clone())?;
        } else {
            memory.set_from(source_memory)?;
            context.frame.set_initialized(self.local_id.clone())?;
            if !self_type_is_copy {
                context.consume_place(place, source_memory, self_type)?;
            }
        }
        Ok(true)
    }

    /// Bind `name @ ..` in a slice pattern: `memory` holds the specified index range of the
    /// array or slice at `base`.
    ///
    /// `matched_type` is the type of those elements together: `[T; n]` when the pattern
    /// matches an array, `[T]` when it matches a slice.
    pub fn bind_subslice(
        &self,
        matched_type: &Type,
        item_type: &Type,
        index_range: Range<usize>,
        base: &Place,
        memory: &MemoryRef,
        context: &mut ExecutionContext<'_, '_>,
    ) -> Result<()> {
        let local_memory = context.frame.local_memory(&self.local_id)?;
        if self.is_by_ref() {
            let word = size_of::<usize>();
            // Never null, like any reference: see `Rvalue::Ref`.
            let address = match memory.addr() {
                0 => item_type.memory_layout(context.definitions)?.alignment,
                address => address,
            };
            local_memory.slice(..word)?.store_value(&address)?;
            // A reference to a slice also says how many elements it covers.
            if matched_type.is_unsized() {
                local_memory
                    .slice(word..2 * word)?
                    .store_value(&index_range.len())?;
            }
            context.frame.set_initialized(self.local_id.clone())?;
        } else {
            local_memory.set_from(memory)?;
            context.frame.set_initialized(self.local_id.clone())?;
            // The elements are tracked one by one, so they are moved out one by one.
            let item_layout = item_type.memory_layout(context.definitions)?;
            if !item_layout.is_copy {
                let item_size = item_layout
                    .size
                    .context(ErrorLevel::Detailed, "unsized item in slice pattern")?;
                for (index_in_memory, original_index) in index_range.enumerate() {
                    let item_place = base
                        .clone()
                        .project(Projection::unnamed_field(original_index));
                    let item_memory = memory
                        .slice(index_in_memory * item_size..(index_in_memory + 1) * item_size)?;
                    context.consume_place(&item_place, &item_memory, item_type)?;
                }
            }
        }
        Ok(())
    }

    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        Ok(Self {
            // `LocalBindingIdent` has identity semantics, so the clone keeps
            // pointing at the same binding.
            local_id: self.local_id.clone(),
            mode: self.mode,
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
