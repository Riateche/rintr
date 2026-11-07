use crate::{
    Result,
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
    override_fn(context, "alloc::alloc::__rust_realloc", realloc)?;
    Ok(())
}

fn alloc(input: BuiltinFunctionInput<'_, '_, '_>) -> Result<MemoryRef> {
    input.ensure_arg_count(0, 2)?;
    let size = input.arguments[0].value.load_value::<usize>()?;
    // `Alignment` has memory representation of `usize`.
    let alignment = input.arguments[1].value.load_value::<usize>()?;
    let mut buffer = input.context.memory().allocate_buffer(size, alignment)?;
    // Nothing owns it, so it outlives this call; `__rust_dealloc` is what frees it.
    buffer.keep();
    input
        .output_memory
        .store_and_clone(&buffer.buffer().range().start)
}

fn dealloc(input: BuiltinFunctionInput<'_, '_, '_>) -> Result<MemoryRef> {
    input.ensure_arg_count(0, 3)?;
    let addr = input.arguments[0].value.load_value::<usize>()?;
    input.context.memory().deallocate_buffer_by_addr(addr)?;
    Ok(MemoryRef::empty())
}

/// Move an allocation to a new buffer of `new_size` bytes with the same alignment.
///
/// The old buffer cannot grow in place, so this always moves: the new buffer gets the first
/// `min(old_size, new_size)` bytes of the old one, including which of them are initialized,
/// and the old one is freed.
fn realloc(input: BuiltinFunctionInput<'_, '_, '_>) -> Result<MemoryRef> {
    input.ensure_arg_count(0, 4)?;
    let addr = input.arguments[0].value.load_value::<usize>()?;
    let old_size = input.arguments[1].value.load_value::<usize>()?;
    // `Alignment` has memory representation of `usize`.
    let alignment = input.arguments[2].value.load_value::<usize>()?;
    let new_size = input.arguments[3].value.load_value::<usize>()?;
    let memory = input.context.memory();
    let mut buffer = memory.allocate_buffer(new_size, alignment)?;
    let copied_size = old_size.min(new_size);
    let old = memory.load_ref(addr, copied_size)?;
    buffer.as_ref().slice(..copied_size)?.set_from(&old)?;
    memory.deallocate_buffer_by_addr(addr)?;
    // Nothing owns it, so it outlives this call; `__rust_dealloc` is what frees it.
    buffer.keep();
    input
        .output_memory
        .store_and_clone(&buffer.buffer().range().start)
}
