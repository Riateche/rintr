use {
    crate::{
        Error, ErrorId, bail,
        context::StdoutSink,
        definitions::{EnumVariantDiscriminantValue, FunctionDefinition, Knowns},
        error::{Context, ErrorLevel, Result, WithErrSpan},
        execution::{
            CallFrame, LocalState, Memory, MemoryRef, Stack, call_function,
            drop_code::find_drop_impl,
            place::{Operand, Place, Projection},
        },
        packages::Definitions,
        type_::Type,
        type_check::LocalId,
    },
    proc_macro2::Span,
    std::borrow::Cow,
};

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
    /// Where this execution's call frames come from. Owned by whoever set the execution up;
    /// every nested call borrows it from its caller.
    pub stack: &'b mut Stack,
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

    /// Mark the place as uninitialized unless it's `Copy`, without dropping the value.
    pub fn consume_place(&mut self, place: &Place, memory: &MemoryRef, type_: &Type) -> Result<()> {
        // `&mut T` is not `Copy`. However, using the same `&mut T` multiple times work because
        // Rust inserts an implicit reborrow wherever a `&mut` is handed on.
        // For now, instead of implementing this reborrow, we just skip dropping it.
        if type_.is_ref_mut() {
            return Ok(());
        }
        // Type should be concrete - no `Knowns` needed.
        if !self.interpreter.is_copy(type_, &Knowns::EMPTY) {
            self.frame.set_place_initialized(place, false);
            memory.unset()?;
        }
        Ok(())
    }

    pub fn consume_operand(&mut self, operand: &Operand, memory: &MemoryRef) -> Result<()> {
        self.consume_place(&operand.place, memory, &operand.type_)
    }

    pub fn execute_drop_for_place(
        &mut self,
        place: &Place,
        type_: &Type,
        memory: &MemoryRef,
    ) -> Result<()> {
        let state = self.frame.state_of_place(place);
        let span = place.local.ident().span().clone();
        self.drop_value(Some(place), &span, &state, memory, type_)?;
        self.frame.set_place_initialized(place, false);
        Ok(())
    }

    /// Drop the value at `memory` by calling the drop code for its type.
    /// Equivalent to `core::ptr::drop_in_place` in Rust code.
    /// `memory` must contain an initialized value of type `type_`.
    ///
    // The pointer is handed over in the frame's one-word drop argument slot, which every
    /// nested drop reuses. That works because
    /// [`execute_drop_code`](crate::execution::execute_drop_code) reads the slot before it
    /// does anything else, leaving a nested call free to overwrite it.
    pub fn call_drop_code(&mut self, memory: &MemoryRef, type_: &Type, span: &Span) -> Result<()> {
        let drop_fn = FunctionDefinition::new_drop_code(type_.clone(), span);
        let drop_arg_memory = self.frame.drop_arg_memory()?;
        drop_arg_memory.store_value(&memory.addr())?;
        call_function(
            self,
            &drop_fn,
            vec![(Cow::Borrowed(span), drop_arg_memory.clone())],
            &MemoryRef::empty(),
            span,
        )?;
        Ok(())
    }

    pub fn execute_drop(&mut self, local: &LocalId) -> Result<()> {
        let type_ = self.frame.local_type(local)?.clone();
        let memory = self.frame.local_memory(local)?;
        let Some(state) = self.frame.set_uninitialized(local) else {
            // Fully uninitialized, nothing to do.
            return Ok(());
        };
        let span = local.ident().span().clone();
        self.drop_value(
            Some(&Place::local(local.clone())),
            &span,
            &state,
            &memory,
            &type_,
        )?;
        memory.unset()?;
        Ok(())
    }

    fn drop_value(
        &mut self,
        place: Option<&Place>,
        span: &Span,
        state: &LocalState,
        memory: &MemoryRef,
        type_: &Type,
    ) -> Result<()> {
        if state.is_uninitialized() {
            return Ok(());
        }
        if state.is_fully_initialized() {
            return self.call_drop_code(memory, type_, span);
        }
        self.drop_partially_initialized_value(place, span, state, memory, type_)
    }

    /// Drop what is left of a value some of whose fields have been moved away.
    ///
    /// The drop code of a type cannot do this on its own: it is written per type, while
    /// which fields are still there is per place. So the walk down to the initialized
    /// sub-places stays here, and only those reach the drop code. Deciding it during
    /// lowering, where the drops are scheduled, is where this belongs eventually.
    fn drop_partially_initialized_value(
        &mut self,
        place: Option<&Place>,
        span: &Span,
        state: &LocalState,
        memory: &MemoryRef,
        type_: &Type,
    ) -> Result<()> {
        match type_ {
            Type::Tuple(type_) => {
                let mut pos = 0;
                for (index, field) in type_.fields().iter().enumerate() {
                    let size = field.byte_size(self.interpreter)?;
                    let projection = Projection::Field { index, name: None };
                    let field_state = state.project(&projection);
                    let field_place = place.map(|place| place.clone().project(projection));
                    let field_memory = memory.slice(pos..pos + size)?;
                    self.drop_value(
                        field_place.as_ref(),
                        span,
                        &field_state,
                        &field_memory,
                        field,
                    )?;
                    pos += size;
                }
            }
            Type::Array(type_) => {
                let count = type_
                    .length_value()
                    .context(self.error_level, "array length is not a concrete value")?;
                let size = type_.element_layout(self.interpreter)?;
                for index in 0..count {
                    let projection = Projection::unnamed_field(index);
                    let item_state = state.project(&projection);
                    let item_place = place.map(|place| place.clone().project(projection));
                    let item_memory = memory.slice(index * size..(index + 1) * size)?;
                    self.drop_value(
                        item_place.as_ref(),
                        span,
                        &item_state,
                        &item_memory,
                        type_.item(),
                    )?;
                }
            }
            Type::Enum(_) | Type::Struct(_) => {
                // Running `Drop::drop` needs the whole value, so there is nothing sensible
                // to do once a field has been moved away.
                if find_drop_impl(self, type_).is_some() {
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
                let (fields_memory, fields_definition) = match type_ {
                    Type::Enum(type_) => {
                        // Type should be concrete - no `Knowns` needed.
                        let definition = type_.enum_definition(
                            self.interpreter,
                            &Knowns::EMPTY,
                            self.error_level,
                        )?;
                        if definition.has_discriminant_bytes() {
                            let byte_size = definition.discriminant_type().byte_size();
                            let discriminant_value =
                                EnumVariantDiscriminantValue::load_from_memory(
                                    &memory.slice(..byte_size).with_err_span(span)?,
                                    definition.discriminant_type(),
                                )
                                .with_err_span(span)?;
                            let variant =
                                definition.variant_by_discriminant(&discriminant_value)?;
                            let fields_memory = memory.slice(byte_size..)?;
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
                        // Type should be concrete - no `Knowns` needed.
                        let definition = type_.struct_definition(
                            self.interpreter,
                            &Knowns::EMPTY,
                            self.error_level,
                        )?;
                        (memory.clone(), definition.fields().clone())
                    }
                    _ => unreachable!(),
                };

                let mut pos = 0;
                for field in fields_definition.fields() {
                    let size = field.type_().byte_size(self.interpreter)?;
                    let projection = Projection::Field {
                        index: field.index(),
                        name: field.ident().cloned(),
                    };
                    let field_state = state.project(&projection);
                    let field_place = place.map(|place| place.clone().project(projection));
                    let field_memory = fields_memory.slice(pos..pos + size)?;
                    self.drop_value(
                        field_place.as_ref(),
                        span,
                        &field_state,
                        &field_memory,
                        field.type_(),
                    )?;
                    pos += size;
                }
            }
            // Type has no fields, so we can drop it as a whole.
            _ => self.call_drop_code(memory, type_, span)?,
        }
        Ok(())
    }
}
