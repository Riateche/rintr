//! Float operators, and the intrinsics reached through the `core` API that delegates to them.
//!
//! `core` writes each float operator in terms of itself (`fn neg(self) -> f64 { -self }`),
//! so every one of them needs a built-in override to terminate. Values are printed with
//! `{}`, which is why a whole float has no `.0`.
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
        #![feature(core_float_math)]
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
        1
        2
        1
        2
        2
        1024
        10
        1.4142135
        ",
    );
}

#[test]
fn float_transcendentals() {
    assert_output(
        r#"
        #![feature(core_intrinsics)]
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
        1
        1024
        0
        3
        3
        0
        1
        1.4142135623730951
        16
        ",
    );
}

/// `fabs` is generic over the float type; `copysign` is a concrete pair.
///
/// `from_bits` still appears once, to keep the transmute itself covered: a negative zero
/// is the one sign a literal cannot pin down, since `-0.0` is a negation of a literal
/// rather than a literal of its own.
#[test]
fn float_sign_operations() {
    assert_output(
        r#"
        #![feature(core_float_math, core_intrinsics)]
        fn main() {
            let negative = -1.5f64;
            println!("{}", negative);
            println!("{}", negative.abs());
            println!("{}", core::intrinsics::fabs(3.5f32));
            println!("{}", 1.0f64.copysign(negative));
            println!("{}", core::f64::math::trunc(negative));
            println!("{}", core::f64::math::ceil(negative));
            println!(
                "{}",
                core::intrinsics::copysignf32(2.5, f32::from_bits(0x80000000))
            );
        }
        "#,
        "
        -1.5
        1.5
        3.5
        -1
        -1
        -1
        -2.5
        ",
    );
}

#[test]
fn float_arithmetic() {
    assert_output(
        r#"
        fn main() {
            println!("{}", 1.5f64 + 2.25);
            println!("{}", 1.5f64 - 2.0);
            println!("{}", 1.5f64 * 2.0);
            println!("{}", 3.0f64 / 2.0);
            println!("{}", 7.5f64 % 2.0);
            println!("{}", 1.5f32 + 2.25);
            println!("{}", 3.0f32 / 2.0);
            println!("{}", 7.5f32 % 2.0);
        }
        "#,
        "
        3.75
        -0.5
        3
        1.5
        1.5
        3.75
        1.5
        1.5
        ",
    );
}

#[test]
fn float_negation() {
    assert_output(
        r#"
        fn main() {
            println!("{}", -1.5f64);
            println!("{}", -(-1.5f64));
            println!("{}", -2.5f32);
            let x = 4.0f64;
            println!("{}", -x);
        }
        "#,
        "
        -1.5
        1.5
        -2.5
        -4
        ",
    );
}

#[test]
fn float_compound_assignment() {
    assert_output(
        r#"
        fn main() {
            let mut x = 1.5f64;
            x += 2.5;
            println!("{}", x);
            x -= 0.5;
            println!("{}", x);
            x *= 4.0;
            println!("{}", x);
            x /= 2.0;
            println!("{}", x);
            x %= 4.0;
            println!("{}", x);

            let mut y = 1.5f32;
            y += 2.5;
            println!("{}", y);
        }
        "#,
        "
        4
        3.5
        14
        7
        3
        4
        ",
    );
}

#[test]
fn float_comparison() {
    assert_output(
        r#"
        fn main() {
            println!("{}", 1.5f64 == 1.5);
            println!("{}", 1.5f64 == 2.0);
            println!("{}", 1.5f64 != 2.0);
            println!("{}", 1.5f64 < 2.0);
            println!("{}", 1.5f64 <= 1.5);
            println!("{}", 1.5f64 > 2.0);
            println!("{}", 1.5f64 >= 1.5);
            println!("{}", 1.5f32 < 2.0);
        }
        "#,
        "
        true
        false
        true
        true
        true
        false
        true
        true
        ",
    );
}

/// A NaN is unequal to itself and unordered against everything, which is exactly why
/// `PartialOrd` and not `Ord` is the trait `core` implements. `is_nan` is `self != self`,
/// so it rests on the same override.
#[test]
fn float_comparison_with_nan() {
    assert_output(
        r#"
        fn main() {
            let nan = f64::from_bits(0x7FF8000000000000);
            println!("{}", nan == nan);
            println!("{}", nan != nan);
            println!("{}", nan < 1.0);
            println!("{}", nan > 1.0);
            println!("{}", nan >= nan);
            println!("{}", nan.is_nan());
        }
        "#,
        "
        false
        true
        false
        false
        false
        true
        ",
    );
}

/// No override here chooses between a checked and a wrapping form the way the integer ones
/// do: a float has nothing to overflow into but an infinity, and dividing by zero is a
/// defined operation rather than a panic.
#[test]
fn float_division_by_zero_is_infinite() {
    assert_output(
        r#"
        fn main() {
            println!("{}", 1.0f64 / 0.0);
            println!("{}", -1.0f64 / 0.0);
            println!("{}", (0.0f64 / 0.0).is_nan());
            println!("{}", 1.0f32 / 0.0);
        }
        "#,
        "
        inf
        -inf
        true
        inf
        ",
    );
}

/// `min` and `max` are `minimum_number_nsz_f64`/`maximum_number_nsz_f64`, whose bodies in
/// `core` are written with `is_nan` and `<=` -- so they need no intrinsic of their own, only
/// the comparison overrides underneath them.
#[test]
fn float_min_and_max() {
    assert_output(
        r#"
        fn main() {
            println!("{}", 1.5f64.min(2.0));
            println!("{}", 1.5f64.max(2.0));
            println!("{}", (-1.5f64).min(2.0));
            println!("{}", 1.5f32.max(2.0));
        }
        "#,
        "
        1.5
        2
        -1.5
        2
        ",
    );
}

/// `*_algebraic` licenses reassociation, not a different answer, so the plain operation is
/// a valid implementation. `*_fast` additionally calls a non-finite value undefined.
#[test]
fn float_algebraic_and_fast_arithmetic() {
    assert_output(
        r#"
        #![feature(core_intrinsics)]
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
        4
        -1
        3
        1.5
        1
        4
        3
        ",
    );
}

/// `float_to_int_unchecked` truncates, where `as` would saturate. The bounds are powers of
/// two so that the widest integer types are checked exactly.
#[test]
fn float_to_int_unchecked() {
    assert_output(
        r#"
        #![feature(core_intrinsics)]
        use core::intrinsics::float_to_int_unchecked;
        fn main() {
            unsafe {
                println!("{}", float_to_int_unchecked::<f64, i32>(1.9));
                println!("{}", float_to_int_unchecked::<f32, u8>(200.5));
                println!("{}", float_to_int_unchecked::<f64, i8>(127.9));
                println!("{}", float_to_int_unchecked::<f64, u64>(0.5));
                println!(
                    "{}",
                    float_to_int_unchecked::<f64, i8>(f64::from_bits(0xBFF8000000000000))
                );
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
        #![feature(core_intrinsics)]
        fn main() {
            println!("{}", unsafe { core::intrinsics::fdiv_fast(1.0f64, 0.0) });
        }
        "#,
        // Undefined behavior.
        rustc: { compile: ok, run: skip },
        @r#"
    Error: undefined behavior: non-finite result in `fdiv_fast`
       ╭─[ main.rs:3:29 ]
       │
     3 │     println!("{}", unsafe { core::intrinsics::fdiv_fast(1.0f64, 0.0) });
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
        #![feature(core_intrinsics)]
        fn main() {
            let nan = f64::from_bits(0x7FF8000000000000);
            println!("{}", unsafe {
                core::intrinsics::float_to_int_unchecked::<f64, i32>(nan)
            });
        }
        "#,
        // Undefined behavior.
        rustc: { compile: ok, run: skip },
        @"
    Error: undefined behavior: `float_to_int_unchecked` called with NaN
       ╭─[ main.rs:5:9 ]
       │
     5 │         core::intrinsics::float_to_int_unchecked::<f64, i32>(nan)
       │         ────────────────────────────┬────────────────────────────
       │                                     ╰────────────────────────────── undefined behavior
    ───╯
    "
    );
}

#[test]
fn float_to_int_unchecked_out_of_range() {
    assert_error!(
        r#"
        #![feature(core_intrinsics)]
        fn main() {
            println!("{}", unsafe {
                core::intrinsics::float_to_int_unchecked::<f64, u8>(300.0)
            });
        }
        "#,
        // Undefined behavior.
        rustc: { compile: ok, run: skip },
        @"
    Error: undefined behavior: `float_to_int_unchecked` called with 300, which does not fit
       ╭─[ main.rs:4:9 ]
       │
     4 │         core::intrinsics::float_to_int_unchecked::<f64, u8>(300.0)
       │         ─────────────────────────────┬────────────────────────────
       │                                      ╰────────────────────────────── undefined behavior
    ───╯
    "
    );
}

/// The bound is exclusive at the top: `128.0` does not fit in an `i8` even though
/// truncation leaves it unchanged.
#[test]
fn float_to_int_unchecked_at_the_boundary() {
    assert_error!(
        r#"
        #![feature(core_intrinsics)]
        fn main() {
            println!("{}", unsafe {
                core::intrinsics::float_to_int_unchecked::<f64, i8>(128.0)
            });
        }
        "#,
        // Undefined behavior.
        rustc: { compile: ok, run: skip },
        @"
    Error: undefined behavior: `float_to_int_unchecked` called with 128, which does not fit
       ╭─[ main.rs:4:9 ]
       │
     4 │         core::intrinsics::float_to_int_unchecked::<f64, i8>(128.0)
       │         ─────────────────────────────┬────────────────────────────
       │                                      ╰────────────────────────────── undefined behavior
    ───╯
    "
    );
}
