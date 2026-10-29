use crate::{
    Context, ErrorLevel, Result,
    builtins::{BuiltinFunctionInput, override_fn},
    context::InterpreterContext,
    execution::MemoryRef,
};

pub fn override_allocator_intrinsics(context: &mut InterpreterContext) -> Result<()> {
    // This is a no-op shim that only exists to prevent making the allocator shims
    // instantly stable.
    override_fn(
        context,
        "alloc::alloc::__rust_no_alloc_shim_is_unstable_v2",
        |_input| Ok(MemoryRef::empty()),
    )?;

    override_fn(context, "alloc::alloc::__rust_alloc", alloc)?;
    override_fn(context, "alloc::alloc::__rust_dealloc", dealloc)?;
    Ok(())
}

fn alloc(input: BuiltinFunctionInput<'_, '_, '_>) -> Result<MemoryRef> {
    input.ensure_arg_count(0, 2)?;
    let size = input.arguments[0].value.load_value::<usize>()?;
    // `Alignment` has memory representation of `usize`.
    let alignment = input.arguments[1].value.load_value::<usize>()?;
    let worst_case_allocation_size = size
        .checked_add(alignment)
        .and_then(|s| s.checked_sub(1))
        .context(ErrorLevel::Detailed, "overflow in alloc")?;
    let mut buffer = input
        .context
        .memory()
        .allocate_buffer(worst_case_allocation_size, 1)?;
    buffer.keep();
    let start_ptr = buffer.buffer().range().start;
    let output_ptr = start_ptr
        .checked_next_multiple_of(alignment)
        .context(ErrorLevel::Detailed, "overflow in alloc")?;
    input.output_memory.store_and_clone(&output_ptr)
}

fn dealloc(input: BuiltinFunctionInput<'_, '_, '_>) -> Result<MemoryRef> {
    input.ensure_arg_count(0, 3)?;
    let addr = input.arguments[0].value.load_value::<usize>()?;
    input.context.memory().deallocate_buffer_by_addr(addr)?;
    Ok(MemoryRef::empty())
}
