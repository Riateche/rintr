use {
    crate::{
        Error, ErrorId, bail,
        context::StdoutSink,
        definitions::{EnumVariantDiscriminantValue, Knowns},
        error::{Context, ErrorLevel, Result, WithErrSpan},
        execution::{
            CallFrame, LocalState, Memory, MemoryRef, call_function,
            place::{Operand, Place, Projection},
        },
        operators::WELL_KNOWN_TRAITS,
        packages::{Definitions, TraitRequest},
        type_::Type,
        type_check::LocalId,
    },
    proc_macro2::Span,
    std::borrow::Cow,
    syn::Ident,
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

    /// Run the drop glue for the value at `memory`, as `ptr::drop_in_place` does.
    ///
    /// Unlike [`Self::execute_drop_for_place`] the value is not a place of this frame -- it
    /// is whatever a raw pointer points at -- so there is no initialization state to consult
    /// and none to clear. The caller is the one promising the value is there and is not
    /// dropped twice, exactly as `drop_in_place`'s own contract requires.
    pub fn drop_value_in_place(
        &mut self,
        memory: &MemoryRef,
        type_: &Type,
        span: &Span,
    ) -> Result<()> {
        self.drop_value(None, span, &LocalState::Initialized, memory, type_)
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
                // TODO: how to detect no impl or error?
                // Type should be concrete - no `Knowns` needed.
                let drop_impl = self.interpreter.trait_impl(
                    type_,
                    TraitRequest::Path(&WELL_KNOWN_TRAITS.drop),
                    &Knowns::EMPTY,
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
                    let drop_arg_memory = self.frame.drop_arg_memory()?;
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
            Type::Parameter(_) | Type::Infer | Type::Unknown(_) | Type::AssociatedType(_) => bail!(
                self.error_level,
                "unresolved type {type_:?} during execution"
            ),
        }
        Ok(())
    }
}
