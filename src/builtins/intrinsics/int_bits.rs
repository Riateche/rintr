//! Bit-counting and bit-reordering intrinsics.
//!
//! These back `count_ones`, `leading_zeros`, `trailing_zeros`, `swap_bytes`,
//! `reverse_bits` and the `ilog` family on every integer type.

use crate::{
    Result,
    builtins::intrinsics::dispatch::{
        ensure_or_ub, integer_param, override_int_unary, with_integer_type,
    },
    context::InterpreterContext,
    type_::IntegerType,
};

pub fn override_int_bits_intrinsics(context: &mut InterpreterContext) -> Result<()> {
    override_int_unary!(context, ctpop, |x: T| Ok(x.count_ones()));
    override_int_unary!(context, ctlz, |x: T| Ok(x.leading_zeros()));
    override_int_unary!(context, cttz, |x: T| Ok(x.trailing_zeros()));
    override_int_unary!(context, bswap, |x: T| Ok(x.swap_bytes()));
    override_int_unary!(context, bitreverse, |x: T| Ok(x.reverse_bits()));

    // The `_nonzero` variants exist so that a backend can skip the zero case; the answer
    // for zero is undefined rather than `BITS`.
    override_int_unary!(context, ctlz_nonzero, |x: T| {
        ensure_or_ub!(x != 0, "`ctlz_nonzero` called with zero");
        Ok(x.leading_zeros())
    });
    override_int_unary!(context, cttz_nonzero, |x: T| {
        ensure_or_ub!(x != 0, "`cttz_nonzero` called with zero");
        Ok(x.trailing_zeros())
    });
    Ok(())
}
