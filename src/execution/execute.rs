//! Running a lowered [`Body`].
//!
//! Everything this stage needs was decided by lowering: every value has a place, every
//! operand is a place, and control flow is structured. So execution is a walk that resolves
//! places to memory and writes rvalues into them -- it never asks where to put a result,
//! because the statement says.

use {
    crate::{
        ErrorLevel, bail,
        definitions::Knowns,
        ensure,
        error::{Context, Error, ErrorId, Result, WithErrSpan, unsupported},
        execution::{
            Block, Body, CallFrame, CallerLocation, ExecutionContext, FrameLayout, MemoryRef,
            StackFrame, Statement, call_function, cast_value, evaluate_const_in_execution_context,
            place::{Operand, Place, Projection, box_pointee, field_at},
            rvalue::{AggregateKind, Callee, Rvalue},
            statement::Arm,
            static_address_in_execution_context,
        },
        layout::MemoryLayoutKind,
        type_::{Type, load_pointee},
        type_check::{Label, Literal, MacroKind},
        vtable::vtable,
    },
    proc_macro2::Span,
    std::borrow::Cow,
};

/// What a wide pointer to `pointee` has to carry beside the address, for a place of
/// `place_type`.
///
/// A function of its own rather than a `match` inside [`Rvalue::execute`]: that one is on the
/// host stack at every level of interpreted recursion, and in a debug build its frame is
/// most of what caps how deep interpreted calls can go.
fn pointer_metadata(
    pointee: &Type,
    place_type: &Type,
    place: &MemoryRef,
    span: &Span,
    context: &ExecutionContext<'_, '_>,
) -> Result<usize> {
    match pointee {
        // A trait object carries a vtable for whatever the place holds.
        // The vtable is already built, so this is a cache hit.
        Type::Dyn(dyn_) => Ok(vtable(
            place_type,
            dyn_,
            context.definitions,
            &Knowns::EMPTY,
            span,
            context.error_level,
        )
        .or_err_span(span)?
        .addr()),
        // Slice pointers are wide. Every slice place is typed `[T; n]`, so the length can be
        // fetched from the place type, whether it came from an array or a pointer.
        _ => match place_type {
            Type::Array(array) => array
                .length_value()
                .context(context.error_level, "array length is not a concrete value")
                .or_err_span(span),
            // A `str` place is exactly its bytes: the dereference that produced it sized the
            // memory from the pointer's own length word, and a `str` is one byte per element.
            // A slice cannot be measured this way -- its elements may be zero-sized.
            Type::Str => Ok(place.len()),
            _ => bail!(Error::new(
                ErrorId::Internal,
                span,
                format!("cannot take a reference to `{place_type}` as a pointer to `{pointee}`"),
                "not a slice",
                context.error_level,
            )),
        },
    }
}

/// Whether a body may `return`.
#[derive(Debug, Clone, Copy, PartialEq)]
enum BodyKind {
    Function,
    Const,
}

/// How a statement finished.
///
/// Much smaller than the analysed body's `ExpressionOutput`: no variant carries a value,
/// because lowering already assigned it before emitting the jump.
#[must_use]
enum Flow {
    Normal,
    /// The span is the jump's own, for an error if it reaches the top of a body.
    Break(Option<Label>, Span),
    Continue(Option<Label>, Span),
    Return(Span),
}

/// Propagate anything that is not ordinary completion.
macro_rules! pass_flow {
    ($flow:expr) => {
        match $flow {
            Flow::Normal => {}
            flow => return Ok(flow),
        }
    };
}

impl Body {
    /// Run this body, leaving its result in `output_memory`.
    ///
    /// `arguments` are the caller's memory; the body's argument locals are initialized from
    /// them, in declaration order.
    pub fn execute(
        &self,
        context: &mut ExecutionContext<'_, '_>,
        arguments: &[MemoryRef],
        output_memory: &MemoryRef,
        caller_location: CallerLocation,
    ) -> Result<()> {
        tracing::trace!("executing block: {}", self.display());
        self.execute_inner(
            context,
            arguments,
            output_memory,
            BodyKind::Function,
            caller_location,
        )
    }

    /// Run this body as a const initializer.
    ///
    /// A const has no function to return from, so a `return` that reaches the top is an
    /// error rather than ordinary completion.
    pub fn execute_const(
        &self,
        context: &mut ExecutionContext<'_, '_>,
        output_memory: &MemoryRef,
    ) -> Result<()> {
        // A const has no caller to report: `Location::caller()` inside one falls back to the
        // position of the call it is made from.
        self.execute_inner(
            context,
            &[],
            output_memory,
            BodyKind::Const,
            CallerLocation::entrypoint(self.primary_span().clone()),
        )
    }

    fn execute_inner(
        &self,
        context: &mut ExecutionContext<'_, '_>,
        arguments: &[MemoryRef],
        output_memory: &MemoryRef,
        kind: BodyKind,
        caller_location: CallerLocation,
    ) -> Result<()> {
        let layout = self.frame_layout().context(
            ErrorLevel::Detailed,
            "missing frame layout at body execution",
        )?;
        // The body's own name is a better location for a stack overflow than the call site,
        // which is only wherever the recursion happened to run out.
        let stack_frame = context
            .stack
            .push_frame(layout.size, layout.alignment, context.error_level)
            .or_err_span(self.primary_span())?;
        let outcome = self.execute_in_frame(
            context,
            &stack_frame,
            layout,
            arguments,
            output_memory,
            kind,
            caller_location,
        );
        // The frame goes back whether the body finished or failed, and the body's own error
        // is the one worth reporting if both went wrong.
        let popped = context.stack.pop_frame(stack_frame);
        outcome.and(popped)
    }

    /// Run the body in a frame that has already been pushed.
    #[allow(clippy::too_many_arguments)]
    fn execute_in_frame(
        &self,
        context: &mut ExecutionContext<'_, '_>,
        stack_frame: &StackFrame,
        layout: &FrameLayout,
        arguments: &[MemoryRef],
        output_memory: &MemoryRef,
        kind: BodyKind,
        caller_location: CallerLocation,
    ) -> Result<()> {
        let mut frame = CallFrame::new(
            stack_frame.memory().clone(),
            &layout.locals,
            self.locals(),
            self.flags(),
            layout.init_flags_memory.clone(),
            caller_location,
        );
        frame.set_all_uninitialized()?;

        ensure!(
            arguments.len() == self.arguments().len(),
            context.error_level,
            "expected {} argument(s), got {}",
            self.arguments().len(),
            arguments.len()
        );
        for (local, value) in self.arguments().iter().zip(arguments) {
            frame.local_memory(local)?.set_from(value)?;
            frame.set_initialized(local.clone())?;
        }

        let mut context = ExecutionContext {
            definitions: context.definitions,
            stdout: context.stdout,
            frame: &mut frame,
            stack: context.stack,
            error_level: context.error_level,
        };
        // In a function, `Return` is ordinary completion: the return place was assigned
        // before the jump, so there is nothing left to do but stop. A const has no function
        // to return from.
        match self.block().execute(self, &mut context)? {
            Flow::Normal => {}
            Flow::Return(_) if kind == BodyKind::Function => {}
            Flow::Return(span) => bail!(Error::new(
                ErrorId::ReturnOutsideFn,
                &span,
                "`return` statement outside of function body",
                "cannot `return` outside of a function",
                context.error_level,
            )),
            Flow::Break(_, span) => bail!(Error::new(
                ErrorId::BreakOutsideLoop,
                &span,
                "`break` outside of a loop or labeled block",
                "cannot `break` outside of a loop or labeled block",
                context.error_level,
            )),
            Flow::Continue(_, span) => bail!(Error::new(
                ErrorId::ContinueOutsideLoop,
                &span,
                "`continue` outside of a loop or labeled block",
                "cannot `continue` outside of a loop or labeled block",
                context.error_level,
            )),
        }
        let result = context.frame.local_memory(self.return_place())?;
        output_memory.set_from(&result)?;
        Ok(())
    }
}

impl Block {
    fn execute(&self, body: &Body, context: &mut ExecutionContext<'_, '_>) -> Result<Flow> {
        let result = execute_statements(&self.statements, body, context);
        for binding in self.temporaries.iter().rev() {
            if let Err(drop_err) = context.execute_drop(binding) {
                if let Err(first_err) = result {
                    return Err(first_err);
                } else {
                    return Err(drop_err);
                }
            }
        }
        result
    }
}

fn execute_statements(
    statements: &[Statement],
    body: &Body,
    context: &mut ExecutionContext<'_, '_>,
) -> Result<Flow> {
    for statement in statements {
        pass_flow!(statement.execute(body, context)?);
    }
    Ok(Flow::Normal)
}

impl Statement {
    fn execute(&self, body: &Body, context: &mut ExecutionContext<'_, '_>) -> Result<Flow> {
        match self {
            Statement::Assign { place, value, span } => {
                context.frame.ensure_place_writable(place, span)?;
                let (memory, type_) = place.resolve(body, span, context)?;
                // Assigning to a union field must not drop what was there: nothing knows
                // which field was live, so there is no old value to run drop code for. Rust
                // keeps this out of reach by requiring union fields to be `Copy` or
                // `ManuallyDrop`, which rintr does not check yet -- so the question is asked
                // here, and only once a drop would otherwise happen, which is rare enough to
                // afford resolving the parent place.
                let mut drop_old_value = true;
                if type_.memory_layout(context.definitions)?.needs_drop
                    && matches!(place.projections.last(), Some(Projection::Field { .. }))
                    && let Some(parent) = place.parent()
                {
                    let (_, parent_type) = parent.resolve(body, span, context)?;
                    drop_old_value = !matches!(parent_type, Type::Union(_));
                }
                if drop_old_value {
                    context.execute_drop_for_place(place, &type_, &memory)?;
                }
                // The statement's span is not attached here: an rvalue that fails already
                // reports where, and adding the assignment on top buries it.
                value.execute(body, &memory, &type_, span, context)?;
                context.frame.set_place_initialized(place, true)?;
                Ok(Flow::Normal)
            }
            Statement::Bind {
                pattern,
                source,
                else_block,
            } => {
                context.frame.ensure_operand_initialized(source)?;
                let (memory, _) = source.resolve(body, context)?;
                if pattern.match_value(&source.place, &memory, context)? {
                    return Ok(Flow::Normal);
                }
                let Some(else_block) = else_block else {
                    bail!(
                        context.error_level,
                        "irrefutable pattern did not match; this is a bug in analysis"
                    );
                };
                match else_block.execute(body, context)? {
                    // The `else` of a `let ... else` has to diverge.
                    Flow::Normal => bail!(
                        context.error_level,
                        "`let ... else` block completed without diverging"
                    ),
                    flow => Ok(flow),
                }
            }
            Statement::If {
                condition,
                then_block,
                else_block,
            } => {
                context.frame.ensure_operand_initialized(condition)?;
                let (memory, _) = condition.resolve(body, context)?;
                let condition_value = memory.load_value::<bool>()?;
                context.consume_operand(condition, &memory)?;
                if condition_value {
                    then_block.execute(body, context)
                } else if let Some(else_block) = else_block {
                    else_block.execute(body, context)
                } else {
                    Ok(Flow::Normal)
                }
            }
            Statement::Loop { label, body: block } => loop {
                match block.execute(body, context)? {
                    Flow::Normal => {}
                    Flow::Continue(target, _) if loop_targets(&target, label) => {}
                    Flow::Break(target, _) if loop_targets(&target, label) => {
                        return Ok(Flow::Normal);
                    }
                    // Aimed at an enclosing loop, or leaving the function.
                    flow => return Ok(flow),
                }
            },
            // A labeled block runs once, but supports labeled `break`s.
            // Every other flow carries on outwards, to the loop
            // or the function it belongs to.
            Statement::LabeledBlock { label, body: block } => {
                match block.execute(body, context)? {
                    Flow::Normal => Ok(Flow::Normal),
                    Flow::Break(Some(target), _) if target == *label => Ok(Flow::Normal),
                    flow => Ok(flow),
                }
            }
            Statement::Match { scrutinee, arms } => {
                context.frame.ensure_operand_initialized(scrutinee)?;
                let (memory, _) = scrutinee.resolve(body, context)?;
                let mut output = None;
                for arm in arms {
                    // An arm drops what it owns itself: its body's locals when the body's
                    // block ends, its pattern's bindings once the body is done.
                    match arm.execute(body, context, &scrutinee.place, &memory)? {
                        ArmOutput::Matched(flow) => {
                            output = Some(flow);
                            break;
                        }
                        ArmOutput::NotMatched => {}
                    }
                }
                output.ok_or_else(|| {
                    Error::new_spanless(
                        ErrorId::NonExhaustivePatterns,
                        "no match arm matched the value",
                        context.error_level,
                    )
                })
            }
            Statement::Break { label, span } => Ok(Flow::Break(label.clone(), span.clone())),
            Statement::Continue { label, span } => Ok(Flow::Continue(label.clone(), span.clone())),
            Statement::Return { span } => Ok(Flow::Return(span.clone())),
            Statement::TemporaryFrame {
                statements,
                temporaries,
            } => {
                let result = execute_statements(statements, body, context);
                for binding in temporaries.iter().rev() {
                    context.execute_drop(binding)?;
                }
                result
            }
        }
    }
}

enum ArmOutput {
    Matched(Flow),
    NotMatched,
}

impl Arm {
    fn execute(
        &self,
        body: &Body,
        context: &mut ExecutionContext<'_, '_>,
        place: &Place,
        operand_memory: &MemoryRef,
    ) -> Result<ArmOutput> {
        if !self.pattern.match_value(place, operand_memory, context)? {
            return Ok(ArmOutput::NotMatched);
        }
        if let Some(guard) = &self.guard {
            match guard.block.execute(body, context)? {
                Flow::Normal => {}
                flow => return Ok(ArmOutput::Matched(flow)),
            }
            let (memory, _) = guard.condition.resolve(body, context)?;
            if !memory.load_value::<bool>()? {
                return Ok(ArmOutput::NotMatched);
            }
        }
        let result = self.body.execute(body, context);
        if let Err(drop_err) = self
            .pattern
            .try_for_each_binding(&mut |local| context.execute_drop(local))
        {
            if let Err(first_err) = result {
                return Err(first_err);
            } else {
                return Err(drop_err);
            }
        }
        result.map(ArmOutput::Matched)
    }
}

/// Whether a jump aims at a loop carrying `loop_label`.
///
/// An unlabelled jump always takes the innermost loop, so the control flow won't propagate to outer loops.
/// Only loops use this function. A labeled block matches its own label and nothing else, since an unlabelled
/// jump is not allowed to leave a labeled block.
fn loop_targets(jump_label: &Option<Label>, loop_label: &Option<Label>) -> bool {
    match jump_label {
        None => true,
        Some(target) => loop_label.as_ref() == Some(target),
    }
}

impl Operand {
    /// The memory this operand reads, and the type of what lives there.
    ///
    /// Errors are reported against the operand's own span -- the source that produced the
    /// value -- rather than the statement consuming it.
    fn resolve(
        &self,
        body: &Body,
        context: &mut ExecutionContext<'_, '_>,
    ) -> Result<(MemoryRef, Type)> {
        self.place.resolve(body, &self.span, context)
    }
}

impl Place {
    /// The memory this place designates, and the type of what lives there.
    ///
    /// The type is carried along because each projection needs it: a field's offset is the
    /// sum of the sizes of the fields before it, and a deref needs to know how much to read.
    fn resolve(
        &self,
        body: &Body,
        span: &Span,
        context: &mut ExecutionContext<'_, '_>,
    ) -> Result<(MemoryRef, Type)> {
        let mut memory = context
            .frame
            .local_memory(&self.local)
            .or_err_span(self.local.ident())?;
        let mut type_ = body
            .local_type(&self.local)
            .context(context.error_level, "unknown local")
            .or_err_span(self.local.ident())?
            .clone();

        for projection in &self.projections {
            match projection {
                Projection::Field { index, .. } => {
                    let (offset, size, field_type) =
                        field_at(&type_, *index, context.definitions, context.error_level)
                            .or_err_span(span)?;
                    memory = if let Some(size) = size {
                        memory.slice(offset..offset + size).or_err_span(span)?
                    } else {
                        memory.slice(offset..).or_err_span(span)?
                    };
                    type_ = field_type;
                }
                Projection::Deref => {
                    let Some(target) = type_.pointee().cloned() else {
                        bail!(Error::new(
                            ErrorId::Internal,
                            span,
                            format!("cannot dereference `{type_}`"),
                            "not a reference",
                            context.error_level,
                        ));
                    };
                    // A slice comes back as `[T; n]`: the length moves into the type.
                    (memory, type_) =
                        load_pointee(&memory, &target, context.definitions).or_err_span(span)?;
                }
                Projection::BoxDeref => {
                    (memory, type_) =
                        box_pointee(&memory, &type_, context.definitions, context.error_level)
                            .or_err_span(span)?;
                }
                Projection::Index(_) => {
                    bail!(unsupported(span, "indexing", context.error_level))
                }
            }
        }
        Ok((memory, type_))
    }
}

impl Rvalue {
    /// Compute this value into `memory`, which is where the statement said it goes.
    fn execute(
        &self,
        body: &Body,
        memory: &MemoryRef,
        type_: &Type,
        span: &Span,
        context: &mut ExecutionContext<'_, '_>,
    ) -> Result<()> {
        match self {
            Rvalue::Place(place) => {
                context.frame.ensure_operand_initialized(place)?;
                let (source, _) = place.resolve(body, context)?;
                memory.set_from(&source).with_err_span(span)?;
                context.consume_operand(place, &source)?;
            }
            Rvalue::Ref { place, .. } => {
                context.frame.ensure_operand_initialized(place)?;
                let (target, target_type) = place.resolve(body, context)?;
                let word = size_of::<usize>();
                let address = match target.addr() {
                    // Memory with no bytes has no buffer, so no address of its own.
                    // However, a reference cannot be null, so the alignment value
                    // is used instead.
                    0 => target_type.memory_layout(context.definitions)?.alignment,
                    address => address,
                };
                memory.slice(..word)?.store_value(&address)?;
                if let Some(pointee) = type_.pointee().filter(|pointee| pointee.is_unsized()) {
                    let metadata = pointer_metadata(pointee, &target_type, &target, span, context)?;
                    memory.slice(word..2 * word)?.store_value(&metadata)?;
                }
            }
            Rvalue::Call {
                callee,
                arguments,
                span: call_site,
            } => {
                let mut values = Vec::with_capacity(arguments.len());
                for argument in arguments {
                    context.frame.ensure_operand_initialized(argument)?;
                    let (value, _) = argument.resolve(body, context)?;
                    // Each argument reports against its own source, not the call's.
                    values.push((Cow::Borrowed(&argument.span), value));
                }
                let function = match callee {
                    Callee::Function(function) => function.clone(),
                    Callee::Place(operand) => {
                        let (memory, _) = operand.resolve(body, context)?;
                        memory.load_fn(context.memory())?
                    }
                    Callee::VtableSlot(slot) => {
                        let word = size_of::<usize>();
                        let (_, receiver) = values
                            .first_mut()
                            .context(context.error_level, "a vtable call has no receiver")
                            .or_err_span(span)?;
                        // The receiver is a wide pointer: the data address, then the vtable.
                        let vtable = receiver.slice(word..2 * word)?.load_value::<usize>()?;
                        let function = context
                            .memory()
                            .load_ref(vtable + slot * word, word)?
                            .load_fn(context.memory())?;
                        // The method this reaches takes `&Concrete`, which is one word, so
                        // the metadata the call site carried is dropped here.
                        let data = receiver.slice(..word)?;
                        *receiver = data;
                        function
                    }
                };
                call_function(context, &function, values, memory, span, Some(call_site))?;
                for argument in arguments {
                    let (value, _) = argument.resolve(body, context)?;
                    context.consume_operand(argument, &value)?;
                }
            }
            Rvalue::Cast {
                operand,
                action,
                span,
            } => {
                context.frame.ensure_operand_initialized(operand)?;
                let (value, _) = operand.resolve(body, context)?;
                cast_value(&value, memory, action).or_err_span(span)?;
                context.consume_operand(operand, &value)?;
            }
            Rvalue::Aggregate {
                kind,
                memory_layout,
                variant_index,
                operands,
                ..
            } => {
                let memory_layout = memory_layout
                    .as_ref()
                    .context(ErrorLevel::Detailed, "non-concrete type at execution")?;
                let memory_layout_size = memory_layout
                    .size
                    .context(ErrorLevel::Detailed, "unsized type in Rvalue")?;
                ensure!(
                    memory.len() == memory_layout_size,
                    ErrorLevel::Detailed,
                    "memory length mismatch"
                );

                if let MemoryLayoutKind::Enum(enum_layout) = &memory_layout.kind {
                    let variant_index =
                        variant_index.context(ErrorLevel::Detailed, "missing variant index")?;
                    enum_layout.write_tag(variant_index, memory)?;
                }

                for (index, operand) in operands.iter().enumerate() {
                    context.frame.ensure_operand_initialized(operand)?;
                    let (value, _) = operand.resolve(body, context)?;

                    let (offset, size) = match &memory_layout.kind {
                        MemoryLayoutKind::StructOrTuple(layout) => {
                            let layout = layout
                                .fields
                                .get(index)
                                .context(ErrorLevel::Detailed, "field number mismatch")?;
                            (
                                layout.offset,
                                layout
                                    .layout
                                    .size
                                    .context(ErrorLevel::Detailed, "unsized aggregate item")?,
                            )
                        }
                        MemoryLayoutKind::Array(layout) => (
                            layout.stride * index,
                            layout
                                .item_layout
                                .size
                                .context(ErrorLevel::Detailed, "unsized aggregate item")?,
                        ),
                        MemoryLayoutKind::Enum(layout) => {
                            let variant_index = variant_index
                                .context(ErrorLevel::Detailed, "missing variant index")?;
                            let variant = layout
                                .variants
                                .get(variant_index)
                                .context(ErrorLevel::Detailed, "invalid variant index")?;
                            let layout = variant
                                .fields
                                .get(index)
                                .context(ErrorLevel::Detailed, "field number mismatch")?;
                            (
                                layout.offset,
                                layout
                                    .layout
                                    .size
                                    .context(ErrorLevel::Detailed, "unsized aggregate item")?,
                            )
                        }
                        MemoryLayoutKind::Union(layout) => {
                            // `index` is the operand's position, which for a union is always
                            // 0 and says nothing about which field it initializes.
                            let AggregateKind::Union { field_index, .. } = kind else {
                                bail!(
                                    ErrorLevel::Detailed,
                                    "union memory layout for a non-union aggregate"
                                );
                            };
                            let layout = layout
                                .fields
                                .get(*field_index)
                                .context(ErrorLevel::Detailed, "invalid union field index")?;
                            (
                                layout.offset,
                                layout
                                    .layout
                                    .size
                                    .context(ErrorLevel::Detailed, "unsized union field")?,
                            )
                        }
                        MemoryLayoutKind::Single => {
                            bail!(ErrorLevel::Detailed, "non-aggregate memory layout");
                        }
                    };

                    memory.slice(offset..offset + size)?.set_from(&value)?;
                    context.consume_operand(operand, &value)?;
                }
            }
            Rvalue::Repeat { operand, count } => {
                context.frame.ensure_operand_initialized(operand)?;
                let (value, _) = operand.resolve(body, context)?;
                let count = count
                    .as_usize()
                    .context(context.error_level, "array length is not a concrete value")
                    .or_err_span(span)?;
                let size = value.len();
                for index in 0..count {
                    memory
                        .slice(index * size..(index + 1) * size)
                        .or_err_span(span)?
                        .set_from(&value)
                        .or_err_span(span)?;
                }
                // Consumed once, however many copies were written: the operand had to be
                // `Copy` for this to be allowed at all, so consuming is a no-op unless
                // analysis let a one-element repeat of a move-only value through.
                context.consume_operand(operand, &value)?;
            }
            Rvalue::Literal(literal) => {
                // The literal's type is the type of the place it is going into.
                let literal = Literal {
                    type_: type_.clone(),
                    syn_repr: literal.clone(),
                };
                literal.value(memory, context)?;
            }
            Rvalue::ConstParameterValue(value) => {
                value.store(memory)?;
            }
            Rvalue::FunctionPointer(function) => {
                memory.store_fn(function, context.memory())?;
            }
            Rvalue::Const(definition) => {
                evaluate_const_in_execution_context(context, definition, memory, span)?;
            }
            Rvalue::StaticAddress(definition) => {
                static_address_in_execution_context(context, definition, memory, span)?;
            }
            Rvalue::Macro { kind, arguments } => {
                execute_macro(body, *kind, arguments, span, context)?;
            }
        }
        Ok(())
    }
}

fn execute_macro(
    body: &Body,
    kind: MacroKind,
    arguments: &[Operand],
    span: &Span,
    context: &mut ExecutionContext<'_, '_>,
) -> Result<()> {
    let mut displayed = Vec::with_capacity(arguments.len());
    for argument in arguments {
        context.frame.ensure_operand_initialized(argument)?;
        let (value, type_) = argument.resolve(body, context)?;
        displayed.push(
            type_
                .display_value(&value, context.definitions)
                .or_err_span(&argument.span)?,
        );
    }
    match kind {
        MacroKind::PrintlnOld => {
            let mut output = displayed
                .into_iter()
                .next()
                .context(context.error_level, "missing argument for `println_old!`")
                .or_err_span(span)?;
            output.push('\n');
            let stdout = context.stdout.ok_or_else(|| {
                Error::new(
                    ErrorId::ConstStdoutAccess,
                    span,
                    "cannot print during const evaluation",
                    "not allowed in a const context",
                    context.error_level,
                )
            })?;
            stdout.print(output)?;
        }
        MacroKind::Assert => {
            let argument = arguments
                .first()
                .context(context.error_level, "missing argument for `assert!`")
                .or_err_span(span)?;
            let (value, _) = argument.resolve(body, context)?;
            ensure!(
                value.load_value::<bool>()?,
                Error::new(
                    ErrorId::AssertionFailed,
                    &argument.span,
                    "assertion failed",
                    "this is false",
                    context.error_level,
                )
            );
        }
        MacroKind::AssertEq => {
            let [left, right] = displayed.as_slice() else {
                bail!(
                    Error::new_spanless(
                        ErrorId::Internal,
                        "assert_eq! takes 2 arguments",
                        context.error_level,
                    )
                    .or_span(span)
                );
            };
            ensure!(
                left == right,
                // The comparison spans both arguments, so the macro call is the location;
                // the label stays short because the message itself is multi-line.
                Error::new(
                    ErrorId::AssertionFailed,
                    span,
                    format!(
                        "assertion failed: `(left == right)`\n  left: `{left}`\n right: `{right}`"
                    ),
                    "assertion failed",
                    context.error_level,
                )
            );
        }
    }
    for argument in arguments {
        let (value, _) = argument.resolve(body, context)?;
        context.consume_operand(argument, &value)?;
    }
    Ok(())
}
