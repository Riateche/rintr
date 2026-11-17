use {
    crate::{
        bail,
        context::StdoutSink,
        definitions::FunctionDefinition,
        error::{Context, Error, ErrorId, ErrorLevel, Result, WithErrSpan},
        execution::{
            CallFrame, Memory, MemoryRef, Stack, box_pointee, call_drop_impl, call_function,
            place::{Operand, Place, Projection},
        },
        layout::MemoryLayoutKind,
        packages::Definitions,
        type_::Type,
        type_check::LocalId,
    },
    proc_macro2::Span,
    std::{borrow::Cow, ops::Range},
};

#[derive(Debug)]
pub struct ExecutionContext<'a, 'b> {
    pub definitions: Definitions<'a>,
    /// Where `println_old!` writes, or `None` if this execution may not print.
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
        self.definitions.memory
    }

    /// Write `text` and a newline to the program's stdout.
    /// Note: during const evaluation, stdout is not available.
    pub fn print_line(&self, mut text: String, span: &Span) -> Result<()> {
        text.push('\n');
        let stdout = self.stdout.ok_or_else(|| {
            Error::new(
                ErrorId::ConstStdoutAccess,
                span,
                "cannot print during const evaluation",
                "not allowed in a const context",
                self.error_level,
            )
        })?;
        stdout.print(text)
    }

    /// Mark the place as uninitialized unless it's `Copy`, without dropping the value.
    pub fn consume_place(&mut self, place: &Place, memory: &MemoryRef, type_: &Type) -> Result<()> {
        if !type_.memory_layout(self.definitions)?.is_copy {
            self.frame.set_place_initialized(place, false)?;
            memory.unset()?;
        }
        Ok(())
    }

    pub fn consume_operand(&mut self, operand: &Operand, memory: &MemoryRef) -> Result<()> {
        if !operand.is_copy {
            self.consume_place(&operand.place, memory, &operand.type_)?;
        }
        Ok(())
    }

    /// Drop whatever is already at `place`, so an assignment can overwrite it.
    pub fn execute_drop_for_place(
        &mut self,
        place: &Place,
        type_: &Type,
        memory: &MemoryRef,
    ) -> Result<()> {
        let span = place.local.ident().span().clone();
        self.drop_value(place, &span, memory, type_)?;
        self.frame.set_place_initialized(place, false)?;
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
        let drop_fn = self.definitions.global_caches.drop_code.get_or_compute(
            type_,
            ErrorLevel::Detailed,
            || Ok(FunctionDefinition::new_drop_code(type_.clone(), span)),
        )?;
        let drop_arg_memory = self.frame.drop_arg_memory()?;
        // Never null, like any `&mut self`: see `Rvalue::Ref`.
        let address = match memory.addr() {
            0 => type_.memory_layout(self.definitions)?.alignment,
            address => address,
        };
        drop_arg_memory.store_value(&address)?;
        call_function(
            self,
            &drop_fn,
            vec![(Cow::Borrowed(span), drop_arg_memory.clone())],
            &MemoryRef::empty(),
            span,
            None,
        )?;
        Ok(())
    }

    pub fn execute_drop(&mut self, local: &LocalId) -> Result<()> {
        let type_ = self.frame.local_type(local)?.clone();
        let memory = self.frame.local_memory(local)?;
        let place = Place::local(local.clone());
        let span = local.ident().span().clone();
        self.drop_value(&place, &span, &memory, &type_)?;
        self.frame.set_place_initialized(&place, false)?;
        memory.unset()?;
        Ok(())
    }

    /// Drop what is still initialized at `place`, as determined by the init flags.
    fn drop_value(
        &mut self,
        place: &Place,
        span: &Span,
        memory: &MemoryRef,
        type_: &Type,
    ) -> Result<()> {
        // Asked before the init flags: a type with no drop glue needs nothing whatever they
        // say, and each of the two checks below allocates a flag path to answer.
        if !type_.memory_layout(self.definitions)?.needs_drop {
            return Ok(());
        }
        if !self.frame.is_place_partially_initialized(place)? {
            return Ok(());
        }
        // A value with tracked parts is taken apart even when all of them are still there:
        // the order an array is dropped in depends on which elements are tracked.
        if self.frame.is_place_initialized(place)? && !self.frame.has_nested_init_flags(place) {
            return self.call_drop_code(memory, type_, span);
        }
        self.drop_partially_initialized_value(place, span, memory, type_)
    }

    /// Drop what is left of a value some of whose fields have been moved away.
    ///
    /// The drop code of a type cannot do this on its own: it is written per type, while which
    /// fields are still there is per place. So the walk down to the still-owned sub-places
    /// stays here; which of them those are is now a flag rather than a guess.
    fn drop_partially_initialized_value(
        &mut self,
        place: &Place,
        span: &Span,
        memory: &MemoryRef,
        type_: &Type,
    ) -> Result<()> {
        let memory_layout = type_.memory_layout(self.definitions)?;
        if !memory_layout.needs_drop {
            return Ok(());
        }
        // A box whose contents were moved out, in whole or in part: what is left of them is
        // dropped by their own flags. `Drop::drop` of the `Box` itself always runs to free the allocation.
        if type_.box_target().is_some() {
            let (pointee, pointee_type) =
                box_pointee(memory, type_, self.definitions, self.error_level).or_err_span(span)?;
            let pointee_place = place.clone().project(Projection::BoxDeref);
            self.drop_value(&pointee_place, span, &pointee, &pointee_type)?;
            let drop_fn = memory_layout
                .drop_impl_method
                .as_ref()
                .context(ErrorLevel::Detailed, "a box with no `Drop` impl")?;
            return call_drop_impl(self, drop_fn, memory, memory_layout.alignment, span);
        }
        if memory_layout.drop_impl_method.is_some() {
            if self.frame.is_place_initialized(place)? {
                return self.call_drop_code(memory, type_, span);
            }
            bail!(
                ErrorLevel::Detailed,
                "partially initialized type with Drop impl"
            );
        }
        match &memory_layout.kind {
            MemoryLayoutKind::StructOrTuple(layout) => {
                for (index, field) in layout.fields.iter().enumerate() {
                    if !field.layout.needs_drop {
                        continue;
                    }
                    let size = field
                        .layout
                        .size
                        .context(ErrorLevel::Detailed, "unsized field in drop")?;
                    let field_memory = memory.slice(field.offset..field.offset + size)?;

                    let projection = Projection::Field {
                        index,
                        name: field.name.clone(),
                    };
                    let field_place = place.clone().project(projection);
                    self.drop_value(&field_place, span, &field_memory, &field.type_)?;
                }
            }
            MemoryLayoutKind::Array(layout) => {
                let count = layout
                    .len
                    .context(self.error_level, "cannot drop a slice in place")?;
                // Rust drops an array that a slice pattern can move out of in pieces, last
                // piece first: each element that can be moved out on its own is a piece, and
                // so is each run of elements between them. Within a run the order is the
                // usual one, first to last.
                let mut pieces: Vec<Range<usize>> = Vec::new();
                let mut run_start = 0;
                for index in 0..count {
                    let item_place = place.clone().project(Projection::unnamed_field(index));
                    if self.frame.has_init_flag(&item_place) {
                        pieces.extend([run_start..index, index..index + 1]);
                        run_start = index + 1;
                    }
                }
                pieces.push(run_start..count);
                for index in pieces.into_iter().rev().flatten() {
                    let item_memory =
                        memory.slice(index * layout.stride..(index + 1) * layout.stride)?;

                    let projection = Projection::unnamed_field(index);
                    let item_place = place.clone().project(projection);
                    self.drop_value(&item_place, span, &item_memory, &layout.item_type)?;
                }
            }
            MemoryLayoutKind::Enum(layout) => {
                let variant_layout = layout.active_variant_after_moves(memory)?;
                for (index, field) in variant_layout.fields.iter().enumerate() {
                    if !field.layout.needs_drop {
                        continue;
                    }
                    let size = field
                        .layout
                        .size
                        .context(ErrorLevel::Detailed, "unsized field in drop")?;
                    let field_memory = memory.slice(field.offset..field.offset + size)?;

                    let projection = Projection::Field {
                        index,
                        name: field.name.clone(),
                    };
                    let field_place = place.clone().project(projection);
                    self.drop_value(&field_place, span, &field_memory, &field.type_)?;
                }
            }
            // Unreachable: a union's `needs_drop` is its own `Drop` impl and nothing else,
            // so it either returned above or was rejected as a partially initialized type
            // with a `Drop` impl.
            MemoryLayoutKind::Union(_) => {}
            MemoryLayoutKind::Single => {}
        }

        Ok(())
    }
}
