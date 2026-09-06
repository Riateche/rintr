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
    call::{call_function, call_main_function, evaluate_const, execute_const_body},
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
        definitions::{Bounds, EnumVariantDiscriminantValue},
        error::{Context, ErrorLevel, Result},
        executable::{DROP_REF_MEMORY, Operand, Place, Projection},
        operators::WELL_KNOWN_TRAITS,
        scopes::{Definitions, TraitRequest},
        type_::Type,
    },
    indexmap::IndexMap,
    std::{borrow::Cow, ops::Range},
    syn::Ident,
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
    pub bounds: &'a Bounds,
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

    pub fn consume_operand(&mut self, operand: &Operand, memory: &MemoryRef) -> Result<()> {
        let is_copy = self.interpreter.is_copy(&operand.type_, &operand.span)
            || self
                .bounds
                .trait_impls(&operand.type_)
                .iter()
                .any(|impl_| impl_.trait_().trait_path() == &WELL_KNOWN_TRAITS.copy);
        if !is_copy {
            self.frame.set_place_initialized(&operand.place, false);
            memory.unset()?;
        }
        Ok(())
    }

    #[allow(dead_code)]
    pub fn execute_drop_for_place(
        &mut self,
        place: &Place,
        type_: &Type,
        memory: &MemoryRef,
    ) -> Result<()> {
        let state = self.frame.state_of_place(place);
        self.drop_value(place, &state, memory, type_)?;
        self.frame.set_place_initialized(place, false);
        Ok(())
    }

    pub fn execute_drop(&mut self, local: &LocalId) -> Result<()> {
        let type_ = self
            .frame
            .local_types
            .get(local)
            .context(self.error_level, "unknown local")?;
        let memory = self.frame.local_memory(local)?;
        let Some(state) = self.frame.local_states.swap_remove(local) else {
            // Fully uninitialized, nothing to do.
            return Ok(());
        };
        self.drop_value(&Place::local(local.clone()), &state, &memory, type_)?;
        memory.unset()?;
        Ok(())
    }

    fn drop_value(
        &mut self,
        place: &Place,
        state: &LocalState,
        memory: &MemoryRef,
        type_: &Type,
    ) -> Result<()> {
        if state.is_uninitialized() {
            return Ok(());
        }
        let span = place.local.ident().span();
        match type_ {
            Type::Numeric(_)
            | Type::Str
            | Type::Never
            | Type::Slice(_)
            | Type::Fn(_)
            | Type::Ref(_)
            | Type::Pointer(_) => {
                // No drop needed.
            }
            Type::Tuple(type_) => {
                let mut pos = 0;
                for (index, field) in type_.fields().iter().enumerate() {
                    let size = field.byte_size(self.interpreter, span)?;
                    let projection = Projection::Field { index, name: None };
                    let field_state = state.project(&projection);
                    let field_place = place.clone().project(projection);
                    let field_memory = memory.slice(pos..pos + size)?;
                    self.drop_value(&field_place, &field_state, &field_memory, field)?;
                    pos += size;
                }
            }
            Type::Enum(_) | Type::Struct(_) => {
                // TODO: how to detect no impl or error?
                let drop_impl = self.interpreter.trait_impl(
                    type_,
                    TraitRequest::Path(&WELL_KNOWN_TRAITS.drop),
                    span,
                    self.error_level,
                );

                let drop_impl = drop_impl.ok();
                if let Some(drop_impl) = drop_impl {
                    if !state.is_fully_initialized() {
                        bail!(Error::new(
                            ErrorId::MoveOutOfTypeImplementingDrop,
                            span,
                            format!(
                                "cannot partially move out of {} that implements `Drop`",
                                type_.description_for_error()
                            ),
                            "partially uninitialized",
                            self.error_level
                        ));
                    }
                    let drop_fn = drop_impl.method(&Ident::new("drop", span.clone()))?;
                    let drop_arg_memory = self.frame.stack_memory.slice(DROP_REF_MEMORY)?;
                    drop_arg_memory.store_value(&memory.addr())?;
                    call_function(
                        self,
                        drop_fn.as_function(),
                        vec![(Cow::Borrowed(span), drop_arg_memory.clone())],
                        &MemoryRef::empty(),
                        span,
                    )?;
                }
                let (fields_memory, fields_definition) = match type_ {
                    Type::Enum(type_) => {
                        let definition =
                            type_.enum_definition(self.interpreter, span, self.error_level)?;
                        if definition.has_discriminant_bytes() {
                            let byte_size = definition.discriminant_type().byte_size();
                            let discriminant_value =
                                EnumVariantDiscriminantValue::load_from_memory(
                                    &memory.slice(..byte_size)?,
                                    definition.discriminant_type(),
                                )?;
                            let variant =
                                definition.variant_by_discriminant(&discriminant_value)?;
                            let fields_memory =
                                memory.slice(definition.discriminant_type().byte_size()..)?;
                            (fields_memory, variant.fields().clone())
                        } else {
                            let fields = definition
                                .variants()
                                .first()
                                .context(self.error_level, "empty enum cannot have values")?
                                .fields()
                                .clone();
                            (memory.clone(), fields)
                        }
                    }
                    Type::Struct(type_) => {
                        let definition =
                            type_.struct_definition(self.interpreter, span, self.error_level)?;
                        (memory.clone(), definition.fields().clone())
                    }
                    _ => unreachable!(),
                };

                let mut pos = 0;
                for field in fields_definition.fields() {
                    let size = field.type_().byte_size(self.interpreter, span)?;
                    let projection = Projection::Field {
                        index: field.index(),
                        name: field.ident().cloned(),
                    };
                    let field_state = state.project(&projection);
                    let field_place = place.clone().project(projection);
                    let field_memory = fields_memory.slice(pos..pos + size)?;
                    self.drop_value(&field_place, &field_state, &field_memory, field.type_())?;
                    pos += size;
                }
            }
            Type::GenericParameter(_)
            | Type::Infer
            | Type::Unknown(_)
            | Type::AssociatedType(_) => bail!(
                self.error_level,
                "unresolved type {type_:?} during execution"
            ),
        }
        Ok(())
    }
}
