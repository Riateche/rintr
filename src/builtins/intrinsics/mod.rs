//! Implementations for the functions `rustc` provides rather than `core` defining them.
//!
//! An intrinsic is declared in `core` without a body, so calling one reports
//! "unsupported intrinsic function" until an override is registered here. Each submodule
//! covers one family and registers its own; the shared dispatch lives in [`dispatch`].

mod allocator;
mod control;
mod dispatch;
mod float;
mod int_arith;
mod int_bits;
mod location;
mod memory;
mod panic;
mod ptr;
mod type_info;

pub(crate) use self::dispatch::with_integer_type;

use crate::{Result, context::LoadContext};

pub fn override_intrinsics(
    context: &mut LoadContext,
    overflow_checks: bool,
    ub_checks: bool,
) -> Result<()> {
    allocator::override_allocator_intrinsics(context)?;
    control::override_control_intrinsics(context, overflow_checks, ub_checks)?;
    int_bits::override_int_bits_intrinsics(context)?;
    int_arith::override_int_arith_intrinsics(context)?;
    float::override_float_intrinsics(context)?;
    location::override_location_intrinsics(context)?;
    memory::override_memory_intrinsics(context)?;
    panic::override_panic_intrinsics(context)?;
    ptr::override_ptr_intrinsics(context)?;
    type_info::override_type_info_intrinsics(context)?;
    Ok(())
}
