use crate::{Result, builtins::override_fn, context::InterpreterContext, execution::MemoryRef};

pub fn override_allocator_intrinsics(context: &mut InterpreterContext) -> Result<()> {
    // This is a no-op shim that only exists to prevent making the allocator shims
    // instantly stable.
    override_fn(
        context,
        "alloc::alloc::__rust_no_alloc_shim_is_unstable_v2",
        |_input| Ok(MemoryRef::empty()),
    )?;
    Ok(())
}
