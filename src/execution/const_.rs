use {
    crate::{
        definitions::ConstDefinition,
        error::{ErrorLevel, Result, WithErrSpan},
        execution,
        execution::{CallFrame, ExecutionContext, InitFlags, MemoryRef, Stack},
        packages::Definitions,
    },
    indexmap::IndexMap,
    proc_macro2::Span,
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
    interpreter: Definitions<'_>,
    body: &execution::Body,
    output_memory: &MemoryRef,
    error_level: ErrorLevel,
) -> Result<MemoryRef> {
    let locals_stack_memory = IndexMap::new();
    let local_types = IndexMap::new();
    let flags = InitFlags::default();
    let mut stack = Stack::new(interpreter.memory, interpreter.stack_config)?;
    // The first `CallFrame` is always empty. `Body::execute` builds the real one
    // from the body's own locals.
    let mut frame = CallFrame::new(
        MemoryRef::empty(),
        &locals_stack_memory,
        &local_types,
        &flags,
        0..0,
    );
    let mut context = ExecutionContext {
        interpreter,
        // Const evaluation never prints -- see `ExecutionContext::stdout`.
        stdout: None,
        frame: &mut frame,
        stack: &mut stack,
        error_level,
    };
    body.execute_const(&mut context, output_memory)?;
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
    if let Some(params) = definition.impl_or_trait_params() {
        params
            .ensure_all_set(context.error_level)
            .or_err_span(span)?;
    }
    let body = definition.lowered_body(context.interpreter, context.error_level)?;
    let locals_stack_memory = IndexMap::new();
    let local_types = IndexMap::new();
    let flags = InitFlags::default();
    let mut frame = CallFrame::new(
        MemoryRef::empty(),
        &locals_stack_memory,
        &local_types,
        &flags,
        0..0,
    );
    let mut const_context = ExecutionContext {
        interpreter: context.interpreter,
        stdout: None,
        frame: &mut frame,
        stack: context.stack,
        error_level: context.error_level,
    };
    body.execute_const(&mut const_context, output_memory)?;
    Ok(output_memory.clone())
}
