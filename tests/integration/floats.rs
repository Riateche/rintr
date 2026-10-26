//! Float intrinsics, reached through the `core` API that delegates to them.
//!
//! `core`'s own float operator impls are defined in terms of the operator being resolved
//! (`fn neg(self) -> f64 { -self }`) and have no built-in override, so arithmetic,
//! comparison and even a unary minus on a float recurse without bound. A negative value
//! therefore comes from `from_bits`, which is a `transmute`, rather than from `-1.5`.
//!
//! The transcendental functions have no public wrapper in `core` -- `f64::exp` and friends
//! live in `std`, which the interpreter does not load -- so those are called as intrinsics.

use crate::{assert_error, runner::assert_output};

/// `sqrtf64`, `floorf64`, `ceilf64`, `truncf64`, `roundf64`, `round_ties_even_f64`,
/// `powif64` and `fmaf64`, plus one `f32` to show the pair is registered at both widths.
#[test]
fn float_rounding_and_roots() {
    assert_output(
        r#"
        use core::f64::math;
        fn main() {
            println!("{}", math::sqrt(2.0));
            println!("{}", math::floor(1.7));
            println!("{}", math::ceil(1.2));
            println!("{}", math::trunc(1.7));
            println!("{}", math::round(1.5));
            println!("{}", math::round_ties_even(2.5));
            println!("{}", math::powi(2.0, 10));
            println!("{}", math::mul_add(2.0, 3.0, 4.0));
            println!("{}", core::f32::math::sqrt(2.0));
        }
        "#,
        "
        1.4142135623730951
        1.0
        2.0
        1.0
        2.0
        2.0
        1024.0
        10.0
        1.4142135
        ",
    );
}

#[test]
fn float_transcendentals() {
    assert_output(
        r#"
        use core::intrinsics;
        fn main() {
            println!("{}", intrinsics::expf64(0.0));
            println!("{}", intrinsics::exp2f64(10.0));
            println!("{}", intrinsics::logf64(1.0));
            println!("{}", intrinsics::log2f64(8.0));
            println!("{}", intrinsics::log10f64(1000.0));
            println!("{}", intrinsics::sinf64(0.0));
            println!("{}", intrinsics::cosf64(0.0));
            println!("{}", intrinsics::powf64(2.0, 0.5));
            println!("{}", intrinsics::exp2f32(4.0));
        }
        "#,
        "
        1.0
        1024.0
        0.0
        3.0
        3.0
        0.0
        1.0
        1.4142135623730951
        16.0
        ",
    );
}

/// `fabs` is generic over the float type; `copysign` is a concrete pair.
#[test]
fn float_sign_operations() {
    assert_output(
        r#"
        fn main() {
            let negative = f64::from_bits(0xBFF8000000000000);
            println!("{}", negative);
            println!("{}", negative.abs());
            println!("{}", core::intrinsics::fabs(3.5f32));
            println!("{}", 1.0f64.copysign(negative));
            println!("{}", core::f64::math::trunc(negative));
            println!("{}", core::f64::math::ceil(negative));
            println!("{}", core::intrinsics::copysignf32(2.5, f32::from_bits(0x80000000)));
        }
        "#,
        "
        -1.5
        1.5
        3.5
        -1.0
        -1.0
        -1.0
        -2.5
        ",
    );
}

/// `*_algebraic` licenses reassociation, not a different answer, so the plain operation is
/// a valid implementation. `*_fast` additionally calls a non-finite value undefined.
#[test]
fn float_algebraic_and_fast_arithmetic() {
    assert_output(
        r#"
        use core::intrinsics;
        fn main() {
            println!("{}", intrinsics::fadd_algebraic(1.5f64, 2.5));
            println!("{}", intrinsics::fsub_algebraic(1.5f64, 2.5));
            println!("{}", intrinsics::fmul_algebraic(1.5f64, 2.0));
            println!("{}", intrinsics::fdiv_algebraic(3.0f64, 2.0));
            println!("{}", intrinsics::frem_algebraic(7.0f64, 2.0));
            println!("{}", unsafe { intrinsics::fadd_fast(1.5f64, 2.5) });
            println!("{}", unsafe { intrinsics::fmul_fast(1.5f32, 2.0) });
        }
        "#,
        "
        4.0
        -1.0
        3.0
        1.5
        1.0
        4.0
        3.0
        ",
    );
}

/// `float_to_int_unchecked` truncates, where `as` would saturate. The bounds are powers of
/// two so that the widest integer types are checked exactly.
#[test]
fn float_to_int_unchecked() {
    assert_output(
        r#"
        use core::intrinsics::float_to_int_unchecked;
        fn main() {
            unsafe {
                println!("{}", float_to_int_unchecked::<f64, i32>(1.9));
                println!("{}", float_to_int_unchecked::<f32, u8>(200.5));
                println!("{}", float_to_int_unchecked::<f64, i8>(127.9));
                println!("{}", float_to_int_unchecked::<f64, u64>(0.5));
                println!("{}", float_to_int_unchecked::<f64, i8>(f64::from_bits(0xBFF8000000000000)));
                println!("{}", float_to_int_unchecked::<f64, i128>(1e30));
            }
        }
        "#,
        "
        1
        200
        127
        0
        -1
        1000000000000000019884624838656
        ",
    );
}

#[test]
fn fdiv_fast_with_a_non_finite_result() {
    assert_error!(
        r#"
        fn main() {
            println!("{}", unsafe { core::intrinsics::fdiv_fast(1.0f64, 0.0) });
        }
        "#,
        @r#"
    Error: undefined behavior: non-finite result in `fdiv_fast`
       ╭─[ main.rs:2:29 ]
       │
     2 │     println!("{}", unsafe { core::intrinsics::fdiv_fast(1.0f64, 0.0) });
       │                             ────────────────────┬───────────────────
       │                                                 ╰───────────────────── undefined behavior
    ───╯
    "#
    );
}

#[test]
fn float_to_int_unchecked_with_nan() {
    assert_error!(
        r#"
        fn main() {
            let nan = f64::from_bits(0x7FF8000000000000);
            println!("{}", unsafe { core::intrinsics::float_to_int_unchecked::<f64, i32>(nan) });
        }
        "#,
        @r#"
    Error: undefined behavior: `float_to_int_unchecked` called with NaN
       ╭─[ main.rs:3:29 ]
       │
     3 │     println!("{}", unsafe { core::intrinsics::float_to_int_unchecked::<f64, i32>(nan) });
       │                             ────────────────────────────┬────────────────────────────
       │                                                         ╰────────────────────────────── undefined behavior
    ───╯
    "#
    );
}

#[test]
fn float_to_int_unchecked_out_of_range() {
    assert_error!(
        r#"
        fn main() {
            println!("{}", unsafe { core::intrinsics::float_to_int_unchecked::<f64, u8>(300.0) });
        }
        "#,
        @r#"
    Error: undefined behavior: `float_to_int_unchecked` called with 300, which does not fit
       ╭─[ main.rs:2:29 ]
       │
     2 │     println!("{}", unsafe { core::intrinsics::float_to_int_unchecked::<f64, u8>(300.0) });
       │                             ─────────────────────────────┬────────────────────────────
       │                                                          ╰────────────────────────────── undefined behavior
    ───╯
    "#
    );
}

/// The bound is exclusive at the top: `128.0` does not fit in an `i8` even though
/// truncation leaves it unchanged.
#[test]
fn float_to_int_unchecked_at_the_boundary() {
    assert_error!(
        r#"
        fn main() {
            println!("{}", unsafe { core::intrinsics::float_to_int_unchecked::<f64, i8>(128.0) });
        }
        "#,
        @r#"
    Error: undefined behavior: `float_to_int_unchecked` called with 128, which does not fit
       ╭─[ main.rs:2:29 ]
       │
     2 │     println!("{}", unsafe { core::intrinsics::float_to_int_unchecked::<f64, i8>(128.0) });
       │                             ─────────────────────────────┬────────────────────────────
       │                                                          ╰────────────────────────────── undefined behavior
    ───╯
    "#
    );
}
