//! Integer arithmetic intrinsics.
//!
//! The `unchecked_*` family is undefined behaviour on overflow rather than wrapping, so
//! each one is written as the `checked_*` operation plus an [`ensure_ub`] on the result.

use crate::{
    Result,
    builtins::intrinsics::dispatch::{
        ensure_or_ub, integer_param, override_int_binary, override_int_binary_pair, store_pair,
        with_integer_type,
    },
    context::InterpreterContext,
    type_::IntegerType,
};

pub fn override_int_arith_intrinsics(context: &mut InterpreterContext) -> Result<()> {
    override_int_binary!(context, unchecked_add, |a, b: T| {
        let (wrapped_value, overflow) = a.overflowing_add(b);
        ensure_or_ub!(!overflow, "overflow in `unchecked_add`");
        Ok(wrapped_value)
    });
    override_int_binary!(context, unchecked_sub, |a, b: T| {
        let (wrapped_value, overflow) = a.overflowing_sub(b);
        ensure_or_ub!(!overflow, "overflow in `unchecked_sub`");
        Ok(wrapped_value)
    });
    override_int_binary!(context, unchecked_mul, |a, b: T| {
        let (wrapped_value, overflow) = a.overflowing_mul(b);
        ensure_or_ub!(!overflow, "overflow in `unchecked_mul`");
        Ok(wrapped_value)
    });

    override_int_binary_pair!(context, add_with_overflow, |a, b: T| Ok(
        a.overflowing_add(b)
    ));
    override_int_binary_pair!(context, mul_with_overflow, |a, b: T| Ok(
        a.overflowing_mul(b)
    ));
    Ok(())
}
