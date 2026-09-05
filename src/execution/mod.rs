//! Runtime support for executing lowered bodies.
//!
//! The walk itself lives in [`crate::executable`]; this module is what it runs against --
//! memory, call frames, and casts. Everything a body needs was decided by analysis and
//! lowering: paths are resolved, calls are bound to concrete functions, every value has a
//! place, and drops are explicit. Nothing here resolves a name or infers a type.

mod call;
mod cast;
mod control_flow;
mod memory;

pub use self::{
    call::{call_function, evaluate_const, execute_const_body},
    cast::cast_value,
    control_flow::Label,
    memory::{Memory, MemoryLoad, MemoryRef, MemoryStore},
};

use {
    crate::{
        Error, ErrorId,
        analysis::LocalId,
        bail,
        context::StdoutSink,
        error::{Context, ErrorLevel, Result},
        executable::{Operand, Place, Projection},
        scopes::Definitions,
    },
    indexmap::IndexMap,
    std::ops::Range,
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
}

/// Locals of a single function or const invocation.
#[derive(Debug)]
pub struct CallFrame<'a> {
    stack_memory: MemoryRef,
    /// `LocalBindingIdent` has identity semantics, so every binding site in the body
    /// gets an entry of its own: shadowed bindings and bindings in sibling blocks never
    /// collide, and a recursive call gets a fresh frame.
    locals_stack_memory: &'a IndexMap<LocalId, Range<usize>>,

    local_states: IndexMap<LocalId, LocalState>,
}

impl<'a> CallFrame<'a> {
    pub fn new(
        stack_memory: MemoryRef,
        locals_stack_memory: &'a IndexMap<LocalId, Range<usize>>,
    ) -> Self {
        Self {
            stack_memory,
            locals_stack_memory,
            local_states: IndexMap::new(),
        }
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

    #[allow(dead_code)]
    pub fn set_uninitialized(&mut self, ident: &LocalId) {
        self.local_states.swap_remove(ident);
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

    pub fn ensure_operand_fully_initialized(&self, operand: &Operand) -> Result<()> {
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
}

#[derive(Debug)]
pub struct ExecutionContext<'a, 'b> {
    pub interpreter: Definitions<'a>,
    /// Where `println!` writes, or `None` if this execution may not print.
    ///
    /// Const evaluation gets `None`: a const must not have side effects, and it can run
    /// during item type resolution, long before the program does. Calls propagate the
    /// field, so a function reached from a const body cannot print either.
    pub stdout: Option<&'a StdoutSink>,
    pub frame: &'b mut CallFrame<'a>,
    pub error_level: ErrorLevel,
}

impl<'a, 'b> ExecutionContext<'a, 'b> {
    /// Memory this execution allocates from and loads references through.
    ///
    /// There is one [`Memory`] per interpreter and every execution shares it, including
    /// const evaluation that runs before the program does (enum discriminants today,
    /// const generics later) -- a value produced by one stage stays addressable in the
    /// next. It comes from [`Definitions`] because being able to run code is exactly
    /// what that handle grants.
    pub fn memory(&self) -> &'a Memory {
        self.interpreter.memory
    }

    pub fn execute_drop(&mut self, binding: &LocalId) -> Result<()> {
        self.frame.set_uninitialized(binding);
        self.frame.local_memory(binding)?.unset()?;
        // TODO: drop
        Ok(())
    }
}
