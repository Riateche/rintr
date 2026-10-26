//! Float intrinsics.
//!
//! Most of them name their width in the symbol -- `sqrtf32`, `sqrtf64` -- rather than
//! taking it as a generic argument, so they are registered in pairs from one body. `f16`
//! and `f128` are unsupported.

use crate::{
    Result,
    builtins::{
        BuiltinFunctionInput,
        intrinsics::dispatch::{
            ensure_or_ub, float_param, integer_param, override_concrete_fn, override_float_binary,
            override_float_pair, override_float_unary, with_float_type, with_integer_type,
        },
        override_fn,
    },
    context::InterpreterContext,
    execution::MemoryRef,
};

/// A `*_fast` operation: undefined behaviour on a non-finite operand or result.
macro_rules! override_float_fast {
    ($context:expr, $($name:ident = $operator:tt,)*) => {
        $(
            override_float_binary!($context, $name, |a, b: F| {
                ensure_or_ub!(
                    a.is_finite() && b.is_finite(),
                    "non-finite operand in `{}`",
                    stringify!($name)
                );
                let output = a $operator b;
                ensure_or_ub!(
                    output.is_finite(),
                    "non-finite result in `{}`",
                    stringify!($name)
                );
                Ok(output)
            });
        )*
    };
}

pub fn override_float_intrinsics(context: &mut InterpreterContext) -> Result<()> {
    override_float_pair!(context, "sqrt", |x| x.sqrt());
    override_float_pair!(context, "sin", |x| x.sin());
    override_float_pair!(context, "cos", |x| x.cos());
    override_float_pair!(context, "exp", |x| x.exp());
    override_float_pair!(context, "exp2", |x| x.exp2());
    override_float_pair!(context, "log", |x| x.ln());
    override_float_pair!(context, "log2", |x| x.log2());
    override_float_pair!(context, "log10", |x| x.log10());
    override_float_pair!(context, "floor", |x| x.floor());
    override_float_pair!(context, "ceil", |x| x.ceil());
    override_float_pair!(context, "trunc", |x| x.trunc());
    override_float_pair!(context, "round", |x| x.round());
    // The only base whose symbol has an underscore before the width.
    override_float_pair!(context, "round_ties_even_", |x| x.round_ties_even());
    override_float_pair!(context, "pow", |a, b| a.powf(b));
    override_float_pair!(context, "copysign", |a, b| a.copysign(b));
    override_float_pair!(context, "fma", |a, b, c| a.mul_add(b, c));
    override_float_pair!(context, "fmuladd", |a, b, c| a.mul_add(b, c));
    // `powi` is the one pair whose second argument is not a float.
    override_concrete_fn!(context, "powif32", |a: f32, n: i32| a.powi(n));
    override_concrete_fn!(context, "powif64", |a: f64, n: i32| a.powi(n));

    override_float_unary!(context, fabs, |x: F| Ok(x.abs()));

    // `*_algebraic` licenses reassociation, not a different answer: the plain operation is
    // a valid implementation, and there is nothing to call undefined.
    override_float_binary!(context, fadd_algebraic, |a, b: F| Ok(a + b));
    override_float_binary!(context, fsub_algebraic, |a, b: F| Ok(a - b));
    override_float_binary!(context, fmul_algebraic, |a, b: F| Ok(a * b));
    override_float_binary!(context, fdiv_algebraic, |a, b: F| Ok(a / b));
    override_float_binary!(context, frem_algebraic, |a, b: F| Ok(a % b));

    override_float_fast!(context,
        fadd_fast = +,
        fsub_fast = -,
        fmul_fast = *,
        fdiv_fast = /,
        frem_fast = %,
    );

    override_fn(
        context,
        "core::intrinsics::float_to_int_unchecked",
        float_to_int_unchecked,
    )?;
    Ok(())
}

/// `float_to_int_unchecked::<Float, Int>(value)`: truncate without the saturating `as`.
///
/// Undefined for a value that is not finite or that truncates to something `Int` cannot
/// hold. The bounds are powers of two, which `f64` represents exactly -- `Int::MAX as f64`
/// would round, and for the wider types it rounds *up*, admitting values that do not fit.
#[allow(
    clippy::useless_conversion,
    reason = "widening to `f64` is only redundant in the `f64` arm"
)]
fn float_to_int_unchecked(input: BuiltinFunctionInput<'_, '_, '_>) -> Result<MemoryRef> {
    input.ensure_arg_count(2, 1)?;
    let float_type = float_param(&input, 0, "float_to_int_unchecked")?;
    let integer_type = integer_param(&input, 1, "float_to_int_unchecked")?;
    let value = with_float_type!(float_type, "float_to_int_unchecked", |F| {
        Ok(f64::from(input.arguments[0].value.load_value::<F>()?))
    })?;
    ensure_or_ub!(
        value.is_finite(),
        "`float_to_int_unchecked` called with {value}"
    );
    let truncated = value.trunc();
    with_integer_type!(integer_type, |Int| {
        let (lowest, past_highest) = if Int::MIN == 0 {
            (0.0, exp2(Int::BITS))
        } else {
            let magnitude = exp2(Int::BITS - 1);
            (-magnitude, magnitude)
        };
        ensure_or_ub!(
            truncated >= lowest && truncated < past_highest,
            "`float_to_int_unchecked` called with {value}, which does not fit"
        );
        input.output_memory.store_and_clone(&(truncated as Int))
    })
}

/// `2^exponent`, exactly, for every width an integer type can have.
fn exp2(exponent: u32) -> f64 {
    f64::from(exponent).exp2()
}
