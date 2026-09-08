use {
    crate::{
        Error, ErrorId, bail,
        error::{Context, ErrorLevel, Result},
        execution::{
            MemoryRef,
            frame_layout::DROP_ARG_MEMORY,
            place::{Operand, Place, Projection},
        },
        type_::Type,
        type_check::LocalId,
    },
    indexmap::IndexMap,
    std::{borrow::Cow, ops::Range},
};

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub enum LocalState {
    Uninitialized,
    Initialized,
    Partial {
        states: IndexMap<Projection, LocalState>,
        other_initialized: bool,
    },
}

#[allow(dead_code)]
impl LocalState {
    pub fn new(initialized: bool) -> Self {
        if initialized {
            LocalState::Initialized
        } else {
            LocalState::Uninitialized
        }
    }

    pub fn is_fully_initialized(&self) -> bool {
        match self {
            LocalState::Uninitialized => false,
            LocalState::Initialized => true,
            LocalState::Partial {
                states,
                other_initialized,
            } => {
                // TODO: what if all sub-places are initialized but `other_initialized` is false?
                *other_initialized && states.values().all(|s| s.is_fully_initialized())
            }
        }
    }

    /// Returns `true` if the local state is [`Uninitialized`].
    ///
    /// [`Uninitialized`]: LocalState::Uninitialized
    #[must_use]
    pub fn is_uninitialized(&self) -> bool {
        matches!(self, Self::Uninitialized)
    }

    /// Returns `true` if the local state is [`Initialized`].
    ///
    /// [`Initialized`]: LocalState::Initialized
    #[must_use]
    pub fn is_initialized(&self) -> bool {
        matches!(self, Self::Initialized)
    }

    /// Returns `true` if the local state is [`Partial`].
    ///
    /// [`Partial`]: LocalState::Partial
    #[must_use]
    pub fn is_partial(&self) -> bool {
        matches!(self, Self::Partial { .. })
    }

    pub fn project(&self, projection: &Projection) -> Cow<'_, LocalState> {
        match self {
            LocalState::Uninitialized | LocalState::Initialized => Cow::Borrowed(self),
            LocalState::Partial {
                states,
                other_initialized,
            } => {
                if let Some(state) = states.get(projection) {
                    Cow::Borrowed(state)
                } else {
                    Cow::Owned(LocalState::new(*other_initialized))
                }
            }
        }
    }
}

/// Locals of a single function or const invocation.
#[derive(Debug)]
pub struct CallFrame<'a> {
    stack_memory: MemoryRef,
    /// `LocalBindingIdent` has identity semantics, so every binding site in the body
    /// gets an entry of its own: shadowed bindings and bindings in sibling blocks never
    /// collide, and a recursive call gets a fresh frame.
    locals_stack_memory: &'a IndexMap<LocalId, Range<usize>>,
    local_types: &'a IndexMap<LocalId, Type>,
    local_states: IndexMap<LocalId, LocalState>,
}

impl<'a> CallFrame<'a> {
    pub fn new(
        stack_memory: MemoryRef,
        locals_stack_memory: &'a IndexMap<LocalId, Range<usize>>,
        local_types: &'a IndexMap<LocalId, Type>,
    ) -> Self {
        Self {
            stack_memory,
            locals_stack_memory,
            local_types,
            local_states: IndexMap::new(),
        }
    }

    pub fn local_type(&self, local: &LocalId) -> Result<&Type> {
        self.local_types
            .get(local)
            .context(ErrorLevel::Detailed, "unknown local")
    }

    pub fn local_memory(&self, ident: &LocalId) -> Result<MemoryRef> {
        let range = self
            .locals_stack_memory
            .get(ident)
            .context(ErrorLevel::Detailed, "unknown local binding")?;
        self.stack_memory.slice(range.clone())
    }

    pub fn set_initialized(&mut self, ident: LocalId) {
        self.local_states.insert(ident, LocalState::Initialized);
    }

    /// Mark local as uninitialized and return its previous state.
    pub fn set_uninitialized(&mut self, ident: &LocalId) -> Option<LocalState> {
        self.local_states.swap_remove(ident)
    }

    #[allow(dead_code)]
    pub fn is_fully_initialized(&self, ident: &LocalId) -> bool {
        self.local_states
            .get(ident)
            .is_some_and(|s| s.is_fully_initialized())
    }

    pub fn set_place_initialized(&mut self, place: &Place, initialized: bool) {
        let mut state = self
            .local_states
            .entry(place.local.clone())
            .or_insert(LocalState::Uninitialized);
        for projection in &place.projections {
            match state {
                LocalState::Uninitialized => {
                    *state = LocalState::Partial {
                        other_initialized: false,
                        states: IndexMap::new(),
                    };
                }
                LocalState::Initialized => {
                    *state = LocalState::Partial {
                        other_initialized: true,
                        states: IndexMap::new(),
                    };
                }
                LocalState::Partial { .. } => {}
            }

            let LocalState::Partial {
                states,
                other_initialized,
            } = state
            else {
                unreachable!()
            };
            state = states
                .entry(projection.clone())
                .or_insert_with(|| LocalState::new(*other_initialized));
        }
        *state = if initialized {
            LocalState::Initialized
        } else {
            LocalState::Uninitialized
        };
    }

    pub fn is_place_fully_initialized(&self, place: &Place) -> bool {
        let Some(mut state) = self.local_states.get(&place.local) else {
            return false;
        };
        for projection in &place.projections {
            match state {
                LocalState::Uninitialized => {
                    return false;
                }
                LocalState::Initialized => {
                    return true;
                }
                LocalState::Partial {
                    states,
                    other_initialized,
                } => {
                    if let Some(next_state) = states.get(projection) {
                        state = next_state;
                    } else {
                        return *other_initialized;
                    };
                }
            }
        }

        state.is_fully_initialized()
    }

    pub fn ensure_operand_initialized(&mut self, operand: &Operand) -> Result<()> {
        if !self.is_place_fully_initialized(&operand.place) {
            bail!(Error::new(
                ErrorId::UninitializedPlace,
                &operand.span,
                format!(
                    "attempt to use {}`{}` without initializing it",
                    if operand.place.projections.is_empty() {
                        "binding "
                    } else {
                        ""
                    },
                    operand.place
                ),
                "uninitialized",
                ErrorLevel::Detailed
            ));
        }
        Ok(())
    }

    #[allow(dead_code)]
    pub fn state_of_place(&self, place: &Place) -> LocalState {
        let Some(mut state) = self.local_states.get(&place.local).cloned() else {
            return LocalState::Uninitialized;
        };
        for projection in &place.projections {
            state = state.project(projection).into_owned();
        }
        state
    }

    pub fn drop_arg_memory(&self) -> Result<MemoryRef> {
        self.stack_memory.slice(DROP_ARG_MEMORY)
    }

    #[allow(dead_code)]
    pub fn local_states(&self) -> &IndexMap<LocalId, LocalState> {
        &self.local_states
    }
}
