//! `as` expressions: what each conversion produces, and which ones are refused.
//!
//! Rust's `as` is one syntax over a dozen unrelated operations, and rintr picks between them
//! during analysis -- so an illegal cast is a diagnostic from the type checker, not something
//! the interpreter discovers on the line that runs it. These tests cover both halves: the
//! value each legal conversion yields, and the reason each refused one gives.

use crate::{
    assert_error,
    runner::{Batch, assert_output},
};

const INTEGER_TYPES: &[&str] = &[
    "i8", "i16", "i32", "i64", "i128", "isize", "u8", "u16", "u32", "u64", "u128", "usize",
];

/// `let a = {value}; println!("{}", a as {to})`, as a test over a table of type pairs.
#[track_caller]
fn check_cast(batch: &mut Batch, value: &str, to: &str, expected: &str) {
    let code = format!(
        r#"
        fn main() {{
            let a = {value};
            println!("{{}}", a as {to});
        }}
        "#
    );
    let output = batch.execute(&code);
    assert_eq!(output.trim(), expected, "for `{value} as {to}`");
}

#[test]
fn integer_to_integer_is_wrapping() {
    let mut batch = Batch::new();
    for type_ in INTEGER_TYPES {
        // Every integer is wide enough to hold 7 and to give it back unchanged.
        check_cast(&mut batch, &format!("7_{type_}"), type_, "7");
        check_cast(&mut batch, &format!("7_{type_}"), "i128", "7");
        check_cast(&mut batch, &format!("7_{type_}"), "u128", "7");
    }
    // Truncation keeps the low bytes.
    check_cast(&mut batch, "300_i32", "u8", "44");
    check_cast(&mut batch, "65_535_u32", "u16", "65535");
    check_cast(&mut batch, "65_536_u32", "u16", "0");
    // Sign is a reading of the bits, not a property they carry.
    check_cast(&mut batch, "255_u8", "i8", "-1");
    check_cast(&mut batch, "128_u8", "i8", "-128");
    // Widening a negative number sign-extends; widening it as unsigned wraps instead.
    check_cast(&mut batch, "-1_i8", "i64", "-1");
    check_cast(&mut batch, "-1_i32", "u8", "255");
    check_cast(&mut batch, "-1_i32", "u64", "18446744073709551615");
    batch.finish();
}

#[test]
fn integer_to_float_rounds() {
    let mut batch = Batch::new();
    check_cast(&mut batch, "5_i32", "f64", "5");
    check_cast(&mut batch, "(-3_i32)", "f64", "-3");
    check_cast(&mut batch, "0_u8", "f32", "0");
    // 2^64 - 1 has more significant bits than an `f32` can hold, so it rounds.
    check_cast(
        &mut batch,
        "18_446_744_073_709_551_615_u64",
        "f32",
        "18446744000000000000",
    );
    batch.finish();
}

/// Rust's float-to-integer cast saturates at the bounds and sends NaN to zero, rather than
/// being undefined as the underlying instruction is.
#[test]
fn float_to_integer_saturates() {
    let mut batch = Batch::new();
    check_cast(&mut batch, "2.9_f64", "i32", "2");
    check_cast(&mut batch, "(-29.0_f64)", "i32", "-29");
    check_cast(&mut batch, "1e10_f64", "i32", "2147483647");
    check_cast(&mut batch, "(-15.0_f64)", "u8", "0");
    check_cast(&mut batch, "f32::INFINITY", "u8", "255");
    check_cast(&mut batch, "f32::NAN", "i32", "0");
    batch.finish();
}

#[test]
fn float_to_float_rounds() {
    let mut batch = Batch::new();
    check_cast(&mut batch, "1.5_f32", "f64", "1.5");
    check_cast(&mut batch, "2.25_f64", "f32", "2.25");
    batch.finish();
}

#[test]
fn bool_becomes_zero_or_one() {
    let mut batch = Batch::new();
    for type_ in INTEGER_TYPES {
        check_cast(&mut batch, "true", type_, "1");
        check_cast(&mut batch, "false", type_, "0");
    }
    batch.finish();
}

/// A `char` casts to an integer by its scalar value, which a narrow integer then truncates.
#[test]
fn char_to_integer_is_the_scalar_value() {
    let mut batch = Batch::new();
    check_cast(&mut batch, "'a'", "u32", "97");
    check_cast(&mut batch, "'a'", "u8", "97");
    // U+20AC is 0x20AC, so a `u8` keeps 0xAC.
    check_cast(&mut batch, "'\\u{20AC}'", "u32", "8364");
    check_cast(&mut batch, "'\\u{20AC}'", "u8", "172");
    batch.finish();
}

/// Only `u8` goes the other way, which is what makes every value a valid scalar value.
#[test]
fn u8_becomes_a_char() {
    let mut batch = Batch::new();
    check_cast(&mut batch, "65_u8", "char", "A");
    check_cast(&mut batch, "0_u8", "char", "\0");
    check_cast(&mut batch, "255_u8", "char", "ÿ");
    batch.finish();
}

/// An identity cast is legal for every type, not just the primitive ones, and converts
/// nothing. The cast table in the reference does not list these, but `rustc` accepts them.
#[test]
fn a_cast_to_the_same_type_is_allowed() {
    assert_output(
        r#"
        struct S {
            n: u32,
        }

        fn main() {
            println!("{}", true as bool);
            println!("{}", 'q' as char);
            println!("{}", 5u32 as u32);
            let s = S { n: 3 };
            let same = s as S;
            println!("{}", same.n);
        }
        "#,
        "
        true
        q
        5
        3
        ",
    );
}

#[test]
fn enum_becomes_its_discriminant() {
    assert_output(
        r#"
        enum Counted {
            A,
            B,
            C,
        }
        #[repr(u8)]
        enum Tagged {
            A = 1,
            B = 200,
        }
        enum Negative {
            A = -3,
            B,
        }
        // A single variant with no `#[repr]` stores no discriminant bytes at all, so the
        // value comes from the declaration rather than from memory.
        enum Only {
            Sole = 5,
        }

        fn main() {
            println!("{}", Counted::A as i32);
            println!("{}", Counted::C as i32);
            println!("{}", Tagged::B as u8);
            println!("{}", Tagged::B as i8);
            println!("{}", Negative::A as i32);
            println!("{}", Negative::B as i32);
            println!("{}", Negative::A as u8);
            println!("{}", Only::Sole as u8);
        }
        "#,
        "
        0
        2
        200
        -56
        -3
        -2
        253
        5
        ",
    );
}

#[test]
fn empty_enum_as_number() {
    assert_output(
        r#"
        enum Never {}

        fn main() {
            let e: Never = {
                println!("{}", 1);
                return;
            };
            println!("{}", e as u32);
        }
        "#,
        "
        1
        ",
    );
}

/// The discriminant is read from the value, so a variant held in a binding casts as well as
/// one named by a path.
#[test]
fn enum_in_a_binding_casts() {
    assert_output(
        r#"
        #[repr(u8)]
        enum E {
            A = 1,
            B = 2,
        }

        fn main() {
            let e = E::B;
            println!("{}", e as u32);
        }
        "#,
        "2",
    );
}

/// A reference and a raw pointer to the same thing have the same representation, so these
/// casts move no bytes -- but the mutability may only weaken.
#[test]
fn references_become_pointers() {
    assert_output(
        r#"
        fn main() {
            let mut x = 7u32;
            let p = &x as *const u32;
            unsafe {
                println!("{}", *p);
            }
            let q = &mut x as *mut u32;
            unsafe {
                *q = 8;
                println!("{}", *q);
            }
            // A `&mut` is accepted wherever less is asked for.
            let r = &mut x as *const u32;
            unsafe {
                println!("{}", *r);
            }
            let s = &mut x as &u32;
            println!("{}", s);
        }
        "#,
        "
        7
        8
        8
        8
        ",
    );
}

/// `&[T; N] as *const T` is the array's own address: a pointer to its first element, not to
/// the array.
#[test]
fn array_reference_becomes_an_element_pointer() {
    assert_output(
        r#"
        fn main() {
            let mut a = [1u32, 2, 3];
            let p = &a as *const u32;
            unsafe {
                println!("{}", *p);
            }
            let q = &mut a as *mut u32;
            unsafe {
                *q = 9;
                println!("{}", *q);
            }
            println!("{:?}", a);
        }
        "#,
        "
        1
        9
        [9, 2, 3]
        ",
    );
}

/// A thin pointer's address survives a round trip through an integer.
#[test]
fn pointers_and_integers_convert_both_ways() {
    assert_output(
        r#"
        fn main() {
            let x = 7u32;
            let p = &x as *const u32;
            let address = p as usize;
            let back = address as *const u32;
            unsafe {
                println!("{}", *back);
            }
            println!("{}", p as usize == address);
        }
        "#,
        "
        7
        true
        ",
    );
}

#[test]
fn invalid_pointer_dereference() {
    // TODO: improve error message
    assert_error!(
        r#"
        fn main() {
            let x = 8 as *mut u32;
            unsafe {
                println!("{}", *x);
            }
        }
        "#,
        // Undefined behavior.
        rustc: { compile: ok, run: skip },
        @r#"
    Error: Memory::load_ref: pointer doesn't correspond to any live buffer
       ╭─[ main.rs:4:9 ]
       │
     4 │         println!("{}", *x);
       │         ───┬───
       │            ╰───── Memory::load_ref: pointer doesn't correspond to any live buffer
    ───╯
    "#
    );
}

/// A function is a pointer-sized value, so it has an address like any other.
#[test]
fn function_pointers_have_an_address() {
    assert_output(
        r#"
        fn double(a: u32) -> u32 {
            a + a
        }

        fn main() {
            let address = double as usize;
            println!("{}", address != 0);
            // Narrowing and widening the address again keeps its low byte.
            println!("{}", address as u8 as u32 <= 255);
        }
        "#,
        "
        true
        true
        ",
    );
}

/// A raw pointer converts to any other raw pointer of the same width, in either direction of
/// mutability -- unlike a reference, which never gains it.
#[test]
fn pointers_convert_to_other_pointers() {
    assert_output(
        r#"
        fn main() {
            let mut x = 7u32;
            let p = &mut x as *mut u32;
            let c = p as *const u32;
            let m = c as *mut u32;
            unsafe {
                *m = 11;
                println!("{}", *c);
            }
            // A wide pointer keeps its address and forgets its length.
            let a = [1u32, 2, 3];
            let wide = &a as *const [u32];
            let thin = wide as *const u32;
            unsafe {
                println!("{}", *thin);
            }
        }
        "#,
        "
        11
        1
        ",
    );
}

/// `str` is as wide as `[u8]`: an address and a byte count. So it casts like any other
/// unsized pointee -- to a thin pointer by keeping the address, and to `*const [u8]` by
/// keeping both words.
#[test]
fn str_casts_behind_a_pointer() {
    assert_output(
        r#"
        fn main() {
            let s = "abc";
            let thin = s as *const str as *const u8;
            unsafe {
                println!("{}", *thin);
                println!("{}", *thin.add(2));
            }
            println!("{}", *unsafe { &*s.as_ptr() });

            let bytes = s as *const str as *const [u8];
            println!("{}", unsafe { (&*bytes).len() });

            // Back to `*const str`: both words carried over, so the address still stands.
            let back = bytes as *const str;
            println!("{}", back as *const u8 == thin);
        }
        "#,
        "
        97
        99
        97
        3
        true
        ",
    );
}

/// A wide pointer has no address that fits in an integer, `str` included.
#[test]
fn refuses_str_pointer_as_integer() {
    assert_error!(
        r#"
        fn main() {
            let s = "abc";
            println!("{}", s as *const str as usize);
        }
        "#,
        rustc: "casting `*const str` as `usize` is invalid",
        @r#"
    Error: unable to cast from type `*const str` to primitive type `usize`
       ╭─[ main.rs:3:36 ]
       │
     3 │     println!("{}", s as *const str as usize);
       │                                    ─┬
       │                                     ╰── only a thin pointer has an address that fits in an integer
    ───╯
    "#
    );
}

/// How wide `*const T` is belongs to the instantiation: one word for `T = u8`, two for
/// `T = [u8]`. The body that casts it away is analysed once for both, so the cast has to be
/// the one that keeps the address and nothing else either way. `core` relies on it --
/// `is_null` is `self as *const u8` in exactly such a body.
#[test]
fn pointer_cast_in_a_generic_body_serves_both_widths() {
    assert_output(
        r#"
        fn addr<T: ?Sized>(p: *const T) -> usize {
            p as *const u8 as usize
        }

        fn is_it_null<T: ?Sized>(p: *const T) -> bool {
            p.is_null()
        }

        fn main() {
            let a = [1u8, 2, 3];
            let thin: *const u8 = &a[0];
            let wide: *const [u8] = &a;
            // A wide pointer's address is its first word, which is all a thin one holds.
            println!("{}", addr(thin) == addr(wide));
            println!("{}", addr(wide) == 0);
            println!("{}", wide.is_null());
            println!("{}", is_it_null(wide));
            println!("{}", is_it_null(thin));
        }
        "#,
        "
        true
        false
        false
        false
        false
        ",
    );
}

/// A pointer cast where the pointee is a parameter on both sides keeps everything the
/// pointer holds, since the two widths are the same whatever that width is. `core`'s
/// `cast_const` is that cast; `NonNull::<T>::cast::<U>` is the other half of the pair,
/// casting away a `T` that may be wide to a `U` that is sized, and so thin.
#[test]
fn pointer_cast_between_generic_pointees() {
    assert_output(
        r#"
        fn retype<T: ?Sized, U>(p: *mut T) -> *mut U {
            p as *mut U
        }

        fn main() {
            let mut a = [7u8, 8, 9];
            let wide: *mut [u8] = &mut a;

            // To a sized parameter's pointer: the address stands, the length is dropped.
            unsafe {
                println!("{}", *retype::<[u8], u8>(wide));
            }

            // The same pointee on both sides, so the length survives.
            let same = wide.cast_const();
            unsafe {
                println!("{:?}", &*same);
            }

            let nn: core::ptr::NonNull<[u8; 3]> = core::ptr::NonNull::from(&mut a);
            let cast: core::ptr::NonNull<u8> = nn.cast();
            unsafe {
                println!("{}", *cast.as_ptr());
            }
        }
        "#,
        "
        7
        [7, 8, 9]
        7
        ",
    );
}

/// An array unsizes behind a reference or a raw pointer alike: the address stands and the
/// length is written beside it.
#[test]
fn arrays_unsize_behind_every_pointer() {
    assert_output(
        r#"
        fn main() {
            let mut a = [1u32, 2, 3];
            println!("{:?}", &a as &[u32]);
            println!("{:?}", &mut a as &[u32]);
            println!("{:?}", &mut a as &mut [u32]);
            let p = &a as *const [u32; 3] as *const [u32];
            unsafe {
                println!("{:?}", &*p);
            }
            let q = &mut a as *mut [u32; 3] as *const [u32];
            unsafe {
                println!("{:?}", &*q);
            }
        }
        "#,
        "
        [1, 2, 3]
        [1, 2, 3]
        [1, 2, 3]
        [1, 2, 3]
        [1, 2, 3]
        ",
    );
}

/// The length of `&[T; N]` is a const parameter inside a generic body, so the unsizing cast
/// only gets a real count once the call site substitutes one.
#[test]
fn unsizing_cast_in_a_generic_body() {
    assert_output(
        r#"
        fn show<const N: usize>(a: &[u32; N]) {
            println!("{:?}", a as &[u32]);
        }

        fn main() {
            show(&[1u32, 2, 3]);
            show(&[7u32]);
        }
        "#,
        "
        [1, 2, 3]
        [7]
        ",
    );
}

#[test]
fn casts_in_const_position() {
    assert_output(
        r#"
        const WIDE: i64 = 300;
        const NARROW: u8 = WIDE as u8;

        enum E {
            A = 'a' as isize,
            B = 2.9f64 as isize,
        }

        fn main() {
            println!("{}", NARROW);
            println!("{}", E::A as isize);
            println!("{}", E::B as isize);
        }
        "#,
        "
        44
        97
        2
        ",
    );
}

#[test]
fn refuses_bool_as_float() {
    assert_error!(
        r#"
        fn main() {
            println!("{}", true as f64);
        }
        "#,
        rustc: "casting `bool` as `f64` is invalid",
        @r#"
    Error: unable to cast from primitive type `bool` to primitive type `f64`
       ╭─[ main.rs:2:25 ]
       │
     2 │     println!("{}", true as f64);
       │                         ─┬
       │                          ╰── a `bool`, `char` or enum can only be cast to an integer
    ───╯
    "#
    );
}

#[test]
fn refuses_as_bool() {
    assert_error!(
        r#"
        fn main() {
            println!("{}", 1u8 as bool);
        }
        "#,
        rustc: "cannot cast `u8` as `bool`",
        @r#"
    Error: unable to cast from primitive type `u8` to primitive type `bool`
       ╭─[ main.rs:2:24 ]
       │
     2 │     println!("{}", 1u8 as bool);
       │                        ─┬
       │                         ╰── nothing can be cast to `bool`; compare it instead, as in `x != 0`
    ───╯
    "#
    );
}

#[test]
fn refuses_u16_as_char() {
    assert_error!(
        r#"
        fn main() {
            println!("{}", 1u16 as char);
        }
        "#,
        rustc: "only `u8` can be cast as `char`, not `u16`",
        @r#"
    Error: unable to cast from primitive type `u16` to primitive type `char`
       ╭─[ main.rs:2:25 ]
       │
     2 │     println!("{}", 1u16 as char);
       │                         ─┬
       │                          ╰── only `u8` can be cast to `char`
    ───╯
    "#
    );
}

#[test]
fn refuses_enum_with_fields_as_number() {
    assert_error!(
        r#"
        enum E {
            A(u32),
            B,
        }

        fn main() {
            let e = E::A(1);
            println!("{}", e as u32);
        }
        "#,
        rustc: "non-primitive cast: `E` as `u32`",
        @r#"
    Error: unable to cast from enum `crate::E` to primitive type `u32`
       ╭─[ main.rs:8:22 ]
       │
     8 │     println!("{}", e as u32);
       │                      ─┬
       │                       ╰── only an enum whose variants all have no fields can be cast to an integer
    ───╯
    "#
    );
}

#[test]
fn refuses_struct_as_number() {
    assert_error!(
        r#"
        struct S;

        fn main() {
            let s = S;
            println!("{}", s as u32);
        }
        "#,
        rustc: "non-primitive cast: `S` as `u32`",
        @r#"
    Error: unable to cast from struct `crate::S` to primitive type `u32`
       ╭─[ main.rs:5:22 ]
       │
     5 │     println!("{}", s as u32);
       │                      ─┬
       │                       ╰── an `as` expression can only be used to convert between primitive types or to coerce to a specific trait object
    ───╯
    "#
    );
}

/// `&u32 as *const u8` is not allowed.
#[test]
fn refuses_ref_as_ptr_of_other_type() {
    assert_error!(
        r#"
        fn main() {
            let x = 5u32;
            let p = &x as *const u8;
            println!("{}", p as usize == 0);
        }
        "#,
        rustc: "casting `&u32` as `*const u8` is invalid",
        @"
    Error: unable to cast from type `&u32` to type `*const u8`
       ╭─[ main.rs:3:16 ]
       │
     3 │     let p = &x as *const u8;
       │                ─┬
       │                 ╰── an `as` expression can only be used to convert between primitive types or to coerce to a specific trait object
    ───╯
    "
    );
}

/// Unsizing keeps the element type: an array of `u32` is not a slice of `u8`.
#[test]
fn refuses_array_as_slice_of_other_type() {
    assert_error!(
        r#"
        fn main() {
            let a = [10u32, 20, 30];
            println!("{:?}", &a as &[u8]);
        }
        "#,
        rustc: "non-primitive cast: `&[u32; 3]` as `&[u8]`",
        @r#"
    Error: unable to cast from type `&[u32; 3]` to type `&[u8]`
       ╭─[ main.rs:3:25 ]
       │
     3 │     println!("{:?}", &a as &[u8]);
       │                         ─┬
       │                          ╰── an `as` expression can only be used to convert between primitive types or to coerce to a specific trait object
    ───╯
    "#
    );
}

/// A wide pointer is two words, and an integer has room for only the first.
#[test]
fn refuses_wide_ptr_as_u32() {
    assert_error!(
        r#"
        fn main() {
            let a = [10u32, 20, 30];
            let p = &a as *const [u32];
            println!("{}", p as usize == 0);
        }
        "#,
        rustc: "casting `*const [u32]` as `usize` is invalid",
        @r#"
    Error: unable to cast from type `*const [u32]` to primitive type `usize`
       ╭─[ main.rs:4:22 ]
       │
     4 │     println!("{}", p as usize == 0);
       │                      ─┬
       │                       ╰── only a thin pointer has an address that fits in an integer
    ───╯
    "#
    );
}

#[test]
fn refuses_u32_as_wide_ptr() {
    assert_error!(
        r#"
        fn main() {
            let p = 0usize as *const [u32];
            println!("{}", p as usize == 0);
        }
        "#,
        rustc: "cannot cast `usize` to a pointer that is wide",
        @"
    Error: unable to cast from primitive type `usize` to type `*const [u32]`
       ╭─[ main.rs:2:20 ]
       │
     2 │     let p = 0usize as *const [u32];
       │                    ─┬
       │                     ╰── cannot cast an integer to a wide pointer: the element count has nowhere to come from
    ───╯
    "
    );
}

#[test]
fn cast_to_f16_is_unsupported() {
    assert_error!(
        r#"
        #![feature(f16)]
        fn main() {
            println!("{}", 1u8 as f16);
        }
        "#,
        rustc: ok,
        @r#"
    Error: unsupported f16 type
       ╭─[ main.rs:3:24 ]
       │
     3 │     println!("{}", 1u8 as f16);
       │                        ─┬
       │                         ╰── unsupported
    ───╯
    "#
    );
}

/// `x as *mut _` takes the pointee from the operand. The expected type settles it wherever
/// the cast's result is constrained, but a cast feeding another cast constrains nothing.
#[test]
fn pointee_of_a_cast_target_is_inferred_from_a_reference_operand() {
    assert_output(
        r#"
        fn to_ptr(x: &mut u32) -> *mut u32 {
            x as *mut _
        }

        fn first_byte(x: &mut u32) -> *mut u8 {
            x as *mut _ as *mut u8
        }

        fn as_const(x: &[u32; 2]) -> *const u32 {
            x as *const _ as *const u32
        }

        fn main() {
            let mut value = 7u32;
            let array = [9u32, 10];
            unsafe {
                println!("{}", *to_ptr(&mut value));
                println!("{}", *first_byte(&mut value));
                println!("{}", *as_const(&array));
            }
        }
        "#,
        "
        7
        7
        9
        ",
    );
}

/// Casting a `&mut` to a raw pointer casts a fresh borrow of the referent rather than the
/// reference itself, so the reference stays usable -- whether the cast is written as `as`
/// or is the coercion at an argument or a typed `let`.
#[test]
fn mutable_reference_to_pointer_keeps_reference() {
    assert_output(
        r#"
        fn read(p: *const u32) -> u32 {
            unsafe { *p }
        }
        fn write(p: *mut u32, value: u32) {
            unsafe { *p = value }
        }
        fn main() {
            let mut x = 1u32;
            let r = &mut x;
            let explicit = r as *const u32;
            let coerced: *mut u32 = r;
            write(r, 2);
            println!("{}", read(r));
            println!("{}", unsafe { *explicit });
            write(coerced, 3);
            *r += 1;
            println!("{}", *r);
        }
        "#,
        "
        2
        2
        4
        ",
    );
}
