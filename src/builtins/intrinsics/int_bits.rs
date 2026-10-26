//! Bit-counting and bit-reordering intrinsics.

use crate::{
    Result,
    builtins::intrinsics::dispatch::{integer_param, override_int_unary, with_integer_type},
    context::InterpreterContext,
    type_::IntegerType,
};

pub fn override_int_bits_intrinsics(context: &mut InterpreterContext) -> Result<()> {
    override_int_unary!(context, ctpop, |x: T| Ok(x.count_ones()));
    Ok(())
}
