use {
    crate::{
        definitions::{ConstDefinition, StaticDefinition},
        error::{Context, ErrorLevel, Result, WithErrSpan},
        execution::{
            self, CallFrame, CallerLocation, ExecutionContext, InitFlags, MemoryRef, Stack,
            memory::OwnedMemoryBuffer,
        },
        packages::Definitions,
        type_::Type,
    },
    indexmap::IndexMap,
    proc_macro2::Span,
    std::sync::Arc,
};

/// Evaluate a lowered const body on a stack of its own.
///
/// For a const reached before any program is running -- an enum's discriminants, during item
/// resolution -- so there is no execution in progress to borrow a stack from. A const read
/// inside running code goes through [`evaluate_const`] instead.
///
/// Allocates from the interpreter's single [`Memory`](crate::execution::Memory), reached
/// through `interpreter` -- const evaluation and execution share one, so a const evaluated
/// during item resolution leaves its values addressable later.
pub fn execute_const_body(
    definitions: Definitions<'_>,
    body: &execution::Body,
    output_memory: &MemoryRef,
    error_level: ErrorLevel,
) -> Result<MemoryRef> {
    let locals_stack_memory = IndexMap::new();
    let local_types = IndexMap::new();
    let flags = InitFlags::default();
    let mut stack = Stack::new(definitions.memory, definitions.stack_config)?;
    // The first `CallFrame` is always empty. `Body::execute` builds the real one
    // from the body's own locals.
    let mut frame = CallFrame::new(
        stack.empty_frame_memory()?,
        &locals_stack_memory,
        &local_types,
        &flags,
        0..0,
        CallerLocation::entrypoint(body.primary_span().clone()),
    );
    let mut context = ExecutionContext {
        definitions,
        // Const evaluation never prints -- see `ExecutionContext::stdout`.
        stdout: None,
        frame: &mut frame,
        stack: &mut stack,
        error_level,
    };
    body.execute_const(&mut context, output_memory)?;
    Ok(output_memory.clone())
}

/// Copy a const's value into `output_memory`, evaluating it the first time it is asked for.
///
/// A const is immutable and has no side effects, so every read after the first is a copy of
/// the same bytes -- which is what a use site would have produced anyway. Re-running the body
/// is not cheap: it is a whole interpreted call tree, and one that allocates would leave a
/// fresh allocation behind on every read.
pub fn evaluate_const_in_execution_context(
    context: &mut ExecutionContext<'_, '_>,
    definition: &ConstDefinition,
    output_memory: &MemoryRef,
    span: &Span,
) -> Result<MemoryRef> {
    let definitions = context.definitions;
    let error_level = context.error_level;
    let value =
        definitions
            .global_caches
            .const_values
            .get_or_compute(definition, error_level, || {
                const_value(definitions, definition, span, context.stack, error_level).map(Arc::new)
            })?;
    output_memory.set_from(&value.buffer().as_ref())?;
    Ok(output_memory.clone())
}

/// [`evaluate_const`] for a caller with no execution in progress.
///
/// Shares [`Instantiations::const_values`](crate::instantiations::Instantiations::const_values)
/// with it, so a const read while a type is being parsed and the same const read by running
/// code are one evaluation, and the value stays alive for as long as that memo holds it.
pub fn evaluate_const_with_tmp_stack(
    definitions: Definitions<'_>,
    definition: &ConstDefinition,
    span: &Span,
    error_level: ErrorLevel,
) -> Result<Arc<OwnedMemoryBuffer>> {
    definitions
        .global_caches
        .const_values
        .get_or_compute(definition, error_level, || {
            let mut stack = Stack::new(definitions.memory, definitions.stack_config)?;
            const_value(definitions, definition, span, &mut stack, error_level).map(Arc::new)
        })
}

/// Write the address of a static's memory into `output_memory`, evaluating the static's
/// initializer the first time it is asked for.
///
/// Unlike [`evaluate_const_in_execution_context`], nothing is copied: every use of the static
/// gets the same address, so a `static mut` written through it is seen by every later read.
pub fn static_address_in_execution_context(
    context: &mut ExecutionContext<'_, '_>,
    definition: &StaticDefinition,
    output_memory: &MemoryRef,
    span: &Span,
) -> Result<()> {
    let definitions = context.definitions;
    let error_level = context.error_level;
    let value = definition.value(
        definitions,
        |body| {
            initializer_value(
                definitions,
                body,
                definition.type_(),
                span,
                context.stack,
                error_level,
            )
        },
        error_level,
    )?;
    // Even a zero-sized static has a buffer, and so an aligned address of its own.
    output_memory
        .store_value(&value.buffer().as_ref().addr())
        .or_err_span(span)?;
    Ok(())
}

/// Write the address of the memory a const's value is kept in into `output_memory`,
/// evaluating the const the first time it is asked for.
///
/// The same evaluation [`evaluate_const_in_execution_context`] copies from, so every use
/// gets the same address.
pub fn const_address_in_execution_context(
    context: &mut ExecutionContext<'_, '_>,
    definition: &ConstDefinition,
    output_memory: &MemoryRef,
    span: &Span,
) -> Result<()> {
    let definitions = context.definitions;
    let error_level = context.error_level;
    let value =
        definitions
            .global_caches
            .const_values
            .get_or_compute(definition, error_level, || {
                const_value(definitions, definition, span, context.stack, error_level).map(Arc::new)
            })?;
    output_memory
        .store_value(&value.buffer().as_ref().addr())
        .or_err_span(span)?;
    Ok(())
}

/// Run a const's body, into memory of its own.
fn const_value(
    definitions: Definitions<'_>,
    definition: &ConstDefinition,
    span: &Span,
    stack: &mut Stack,
    error_level: ErrorLevel,
) -> Result<OwnedMemoryBuffer> {
    if let Some(params) = definition.impl_or_trait_params() {
        params.ensure_all_set(error_level).or_err_span(span)?;
    }
    let body = definition.lowered_body(definitions, error_level)?;
    let mut value = initializer_value(
        definitions,
        &body,
        definition.type_(),
        span,
        stack,
        error_level,
    )?;
    if definition.is_generated() {
        // What points at this value is meant to be good for the rest of the program, and can
        // be in a static, which outlives the memo the value is kept in.
        value.keep();
    }
    Ok(value)
}

/// Run the lowered initializer of a const or a static, into memory of its own.
///
/// The value outlives this call: it is handed out as a [`MemoryRef`], so it is allocated from
/// the interpreter's [`Memory`](crate::execution::Memory) rather than from the caller's frame,
/// and stays addressable for as long as the interpreter does.
///
/// Evaluation gets a frame of its own and no stdout: an initializer must not have side
/// effects, and a const can run during item type resolution, long before the program does.
fn initializer_value(
    definitions: Definitions<'_>,
    body: &execution::Body,
    type_: &Type,
    span: &Span,
    stack: &mut Stack,
    error_level: ErrorLevel,
) -> Result<OwnedMemoryBuffer> {
    let layout = type_.memory_layout(definitions).or_err_span(span)?;
    let size = layout
        .size
        .context(ErrorLevel::Detailed, "a const or static cannot be unsized")
        .or_err_span(span)?;
    let output_memory = definitions.memory.allocate_buffer(size, layout.alignment)?;
    let locals_stack_memory = IndexMap::new();
    let local_types = IndexMap::new();
    let flags = InitFlags::default();
    let mut frame = CallFrame::new(
        stack.empty_frame_memory()?,
        &locals_stack_memory,
        &local_types,
        &flags,
        0..0,
        CallerLocation::entrypoint(body.primary_span().clone()),
    );
    let mut const_context = ExecutionContext {
        definitions,
        stdout: None,
        frame: &mut frame,
        stack,
        error_level,
    };
    body.execute_const(&mut const_context, &output_memory.as_ref())?;
    Ok(output_memory)
}
