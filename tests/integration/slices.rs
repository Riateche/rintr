//! `[T]` values, and `&[T]` / `*const [T]` as wide pointers.
//!
//! A slice is `n` values laid out end to end, exactly as an array is. What makes it a slice
//! is that the count lives in the pointer rather than in the type, so `&[T]` is two words --
//! address and element count -- where every other reference is one.
//!
//! Following a pointer to a slice produces a place typed `[T; n]`, so the length travels with
//! the place instead of being re-derived from its byte length -- which is what makes an
//! element with no size at all work.
//!
//! Nothing here relies on a coercion: `&a` is still a `&[T; N]`, so an array reaches a slice
//! through an explicit `as` cast until unsizing lands. `array_does_not_coerce_yet` pins that.

use crate::{assert_error, runner::assert_output};

#[test]
fn wide_pointers_carry_a_length() {
    assert_output(
        r#"
        fn main() {
            println!("{}", core::mem::size_of::<&[u32]>());
            println!("{}", core::mem::size_of::<&mut [u32]>());
            println!("{}", core::mem::size_of::<*const [u32]>());
            println!("{}", core::mem::size_of::<*mut [u32]>());
            println!("{}", core::mem::size_of::<&[u32; 3]>());
            println!("{}", core::mem::size_of::<&u32>());
        }
        "#,
        "
        16
        16
        16
        16
        8
        8
        ",
    );
}

#[test]
fn array_unsizes_with_as_cast() {
    assert_output(
        r#"
        fn main() {
            let a = [10u32, 20, 30];
            println!("{}", &a as &[u32]);
        }
        "#,
        "[10, 20, 30]",
    );
}

/// The whole point of the length word: one function, two arrays of different lengths.
#[test]
fn slice_argument_keeps_its_length() {
    assert_output(
        r#"
        fn show(s: &[u32]) {
            println!("{}", s);
        }

        fn main() {
            let a = [1u32, 2];
            let b = [3u32, 4, 5, 6];
            show(&a as &[u32]);
            show(&b as &[u32]);
        }
        "#,
        "
        [1, 2]
        [3, 4, 5, 6]
        ",
    );
}

/// `&*s` takes the address and length apart and puts them back together again.
#[test]
fn slice_reborrow() {
    assert_output(
        r#"
        fn show(s: &[u32]) {
            println!("{}", s);
        }

        fn pass_on(s: &[u32]) {
            show(&*s);
        }

        fn main() {
            let a = [1u32, 2, 3];
            pass_on(&a as &[u32]);
        }
        "#,
        "[1, 2, 3]",
    );
}

#[test]
fn mutable_slice() {
    assert_output(
        r#"
        fn show_mut(s: &mut [u32]) {
            println!("{}", s);
        }

        fn show(s: &[u32]) {
            println!("{}", s);
        }

        fn main() {
            let mut a = [1u32, 2, 3];
            show_mut(&mut a as &mut [u32]);
            show(&mut a as &[u32]);
        }
        "#,
        "
        [1, 2, 3]
        [1, 2, 3]
        ",
    );
}

#[test]
fn empty_slice() {
    assert_output(
        r#"
        fn show(s: &[u32]) {
            println!("{}", s);
        }

        fn main() {
            let a: [u32; 0] = [];
            show(&a as &[u32]);
        }
        "#,
        "[]",
    );
}

#[test]
fn slice_of_structs() {
    assert_output(
        r#"
        struct P {
            x: u32,
            y: u8,
        }

        fn show(s: &[P]) {
            println!("{}", s);
        }

        fn main() {
            let a = [P { x: 1, y: 2 }, P { x: 3, y: 4 }];
            show(&a as &[P]);
        }
        "#,
        "[P { x: 1, y: 2 }, P { x: 3, y: 4 }]",
    );
}

#[test]
fn slice_of_arrays() {
    assert_output(
        r#"
        fn show(s: &[[u8; 2]]) {
            println!("{}", s);
        }

        fn main() {
            let a = [[1u8, 2], [3, 4], [5, 6]];
            show(&a as &[[u8; 2]]);
        }
        "#,
        "[[1, 2], [3, 4], [5, 6]]",
    );
}

/// A raw pointer to a slice is wide too, and dereferencing one recovers the length.
#[test]
fn raw_pointer_to_slice() {
    assert_output(
        r#"
        fn show(s: &[u32]) {
            println!("{}", s);
        }

        fn main() {
            let mut a = [1u32, 2, 3];
            let p = &a as *const [u32];
            unsafe {
                show(&*p);
            }
            let p2 = &mut a as *const [u32];
            unsafe {
                show(&*p2);
            }
            let p3 = &mut a as *mut [u32];
            unsafe {
                show(&*p2);
            }
        }
        "#,
        "
        [1, 2, 3]
        [1, 2, 3]
        [1, 2, 3]
        ",
    );
}

#[test]
fn slice_has_no_size() {
    assert_error!(
        r#"
        fn main() {
            println!("{}", core::mem::size_of::<[u32]>());
        }
        "#,
        @"
    Error: slice `[u32]` has no known size
            ╭─[ core.rs:999:9 ]
            │
            │         const SIZE: usize = intrinsics::size_of::<Self>();
            │                             ──────────────┬──────────────
            │                                           ╰──────────────── unsized type
    ────────╯
    "
    );
}

/// The length lives in the pointer, so it survives an element with no size at all -- which
/// is why following a pointer to a slice produces a `[T; n]` place rather than a `[T]` one.
#[test]
fn zero_sized_elements() {
    assert_output(
        r#"
        struct U;

        fn show(s: &[()]) {
            println!("{}", s);
        }

        fn show_u(s: &[U]) {
            println!("{}", s);
        }

        fn main() {
            let a = [(); 3];
            let b = [(); 5];
            let c: [(); 0] = [];
            let d = [U, U];
            show(&a as &[()]);
            show(&b as &[()]);
            show(&c as &[()]);
            show_u(&d as &[U]);
        }
        "#,
        "
        [(), (), ()]
        [(), (), (), (), ()]
        []
        [U, U]
        ",
    );
}

/// `&[T; N]` does not yet coerce to `&[T]`; the `as` cast above is the only way across.
/// This flips to working when unsizing lands -- at which point this test is the one to
/// rewrite.
#[test]
fn array_does_not_coerce_yet() {
    assert_error!(
        r#"
        fn main() {
            let a = [1u32, 2, 3];
            let s: &[u32] = &a;
            println!("{}", s);
        }
        "#,
        @"
    Error: type mismatch: expected `[u32]`, provided `[u32; 3]`
       ╭─[ main.rs:2:13 ]
       │
     2 │     let a = [1u32, 2, 3];
       │             ──────┬─────
       │                   ╰─────── type mismatch
    ───╯
    "
    );
}

#[test]
fn array_as_slice_disallows_shared_to_mut() {
    assert_error!(
        r#"
        fn main() {
            let a = [10u32, 20, 30];
            println!("{}", &a as &mut [u32]);
        }
        "#,
        @r#"
    Error: unable to cast from type `&[u32; 3]` to type `&mut [u32]`
       ╭─[ main.rs:3:20 ]
       │
     3 │     println!("{}", &a as &mut [u32]);
       │                    ─┬
       │                     ╰── an `as` expression can only be used to convert between primitive types or to coerce to a specific trait object
    ───╯
    "#
    );
}

#[test]
fn array_as_slice_disallows_shared_to_mut_ptr() {
    assert_error!(
        r#"
        fn main() {
            let a = [10u32, 20, 30];
            println!("{}", &a as *mut [u32]);
        }
        "#,
        @r#"
    Error: unable to cast from type `&[u32; 3]` to type `*mut [u32]`
       ╭─[ main.rs:3:20 ]
       │
     3 │     println!("{}", &a as *mut [u32]);
       │                    ─┬
       │                     ╰── an `as` expression can only be used to convert between primitive types or to coerce to a specific trait object
    ───╯
    "#
    );
}

#[test]
#[ignore = "requires &T as *const T or &mut T as *mut T"]
fn array_as_slice_disallows_shared_ptr_to_mut() {
    assert_error!(
        r#"
        fn main() {
            let a = [10u32, 20, 30];
            println!("{}", &a as *const [u32; 3] as &mut [u32]);
        }
        "#,
        @"

    "
    );
}

#[test]
#[ignore = "requires &T as *const T or &mut T as *mut T"]
fn array_as_slice_disallows_shared_ptr_to_mut_ptr() {
    assert_error!(
        r#"
        fn main() {
            let a = [10u32, 20, 30];
            println!("{}", &a as *const [u32; 3] as *mut [u32]);
        }
        "#,
        @"

    "
    );
}

#[test]
#[ignore = "requires &T as *const T or &mut T as *mut T"]
fn array_as_slice_disallows_ptr_to_ref() {
    assert_error!(
        r#"
        fn main() {
            let a = [10u32, 20, 30];
            println!("{}", &a as *const [u32; 3] as &[u32]);
        }
        "#,
        @"

    "
    );
}

#[test]
#[ignore = "requires &T as *const T or &mut T as *mut T"]
fn array_as_slice_disallows_ptr_mut_to_ref() {
    assert_error!(
        r#"
        fn main() {
            let a = [10u32, 20, 30];
            println!("{}", &mut a as *mut [u32; 3] as &[u32]);
        }
        "#,
        @"

    "
    );
}

#[test]
#[ignore = "requires &T as *const T or &mut T as *mut T"]
fn array_as_slice_disallows_ptr_mut_to_ref_mut() {
    assert_error!(
        r#"
        fn main() {
            let a = [10u32, 20, 30];
            println!("{}", &mut a as *mut [u32; 3] as &mut [u32]);
        }
        "#,
        @"

    "
    );
}
