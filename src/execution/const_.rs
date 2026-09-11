use {
    crate::{
        definitions::ConstDefinition,
        error::{ErrorLevel, Result, WithErrSpan},
        execution,
        execution::{CallFrame, ExecutionContext, MemoryRef},
        packages::Definitions,
    },
    indexmap::IndexMap,
    proc_macro2::Span,
};

/// Evaluate a lowered const body in a frame of its own.
///
/// Allocates from the interpreter's single [`Memory`](crate::execution::Memory), reached
/// through `interpreter` -- const evaluation and execution share one, so a const evaluated
/// during item resolution leaves its values addressable later.
pub fn execute_const_body(
    interpreter: Definitions<'_>,
    body: &execution::Body,
    output_memory: &MemoryRef,
    error_level: ErrorLevel,
    span: &Span,
) -> Result<MemoryRef> {
    let locals_stack_memory = IndexMap::new();
    let local_types = IndexMap::new();
    // The frame is a placeholder: `Body::execute` builds the real one from the body's own
    // locals. This one exists only because `ExecutionContext` needs a frame to borrow.
    let mut frame = CallFrame::new(MemoryRef::empty(), &locals_stack_memory, &local_types);
    let mut context = ExecutionContext {
        interpreter,
        // Const evaluation never prints -- see `ExecutionContext::stdout`.
        stdout: None,
        bounds: body.bounds(),
        frame: &mut frame,
        error_level,
    };
    body.execute_const(&mut context, output_memory, span)?;
    Ok(output_memory.clone())
}

/// Evaluate a const into `output_memory`.
///
/// Const evaluation gets a frame of its own and no stdout: a const must not have side
/// effects, and it can run during item type resolution, long before the program does.
pub fn evaluate_const(
    context: &mut ExecutionContext<'_, '_>,
    definition: &ConstDefinition,
    output_memory: &MemoryRef,
    span: &Span,
) -> Result<MemoryRef> {
    if let Some(generics) = definition.impl_or_trait_params() {
        generics
            .ensure_all_set(context.error_level)
            .or_err_span(span)?;
    }
    let body = definition.lowered_body(context.interpreter, context.error_level)?;
    execute_const_body(
        context.interpreter,
        &body,
        output_memory,
        context.error_level,
        span,
    )
}
