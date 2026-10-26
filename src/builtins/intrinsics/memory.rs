//! Intrinsics that move bytes around through raw pointers.
//!
//! What this memory model can and cannot catch: `Memory::load_ref` fails when no live
//! buffer holds the address, so a wholly dangling pointer is caught. An access that stays
//! inside the host buffer but leaves the logical Rust allocation, a pointer into a buffer
//! that has since been reused, and every provenance rule are *not* modelled, so those stay
//! silently undefined here.

use crate::{
    Result,
    builtins::{BuiltinFunctionInput, intrinsics::dispatch::type_param, override_fn},
    context::InterpreterContext,
    execution::MemoryRef,
    type_::load_pointee,
};

pub fn override_memory_intrinsics(context: &mut InterpreterContext) -> Result<()> {
    override_fn(context, "core::intrinsics::write_via_move", write_via_move)?;
    override_fn(context, "core::ptr::drop_in_place", drop_in_place)?;
    Ok(())
}

fn write_via_move(input: BuiltinFunctionInput<'_, '_, '_>) -> Result<MemoryRef> {
    input.ensure_arg_count(1, 2)?;
    let destination = input.arguments[0].value.load_value::<usize>()?;
    let destination = input
        .context
        .memory()
        .load_ref(destination, input.arguments[1].value.len())?;
    destination.set_from(&input.arguments[1].value)?;
    Ok(MemoryRef::empty())
}

/// `drop_in_place(to_drop)`: run the necessary drop actions for the value the pointer points at.
///
/// `core` declares it as a function that calls itself, so we have to override it.
fn drop_in_place(input: BuiltinFunctionInput<'_, '_, '_>) -> Result<MemoryRef> {
    input.ensure_arg_count(1, 1)?;
    let target = type_param(&input, 0)?;
    // A pointer to a slice is wide, and following it yields the `[T; n]`,
    // which is what makes dropping the elements of a slice possible.
    let (memory, target) =
        load_pointee(&input.arguments[0].value, target, input.context.definitions)?;
    input
        .context
        .call_drop_code(&memory, &target, input.call_span)?;
    Ok(input.output_memory.clone())
}
