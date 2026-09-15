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
//! `&[T; N]` unsizes to `&[T]` wherever a coercion is allowed -- an argument position or a
//! `let` with a type -- and through an explicit `as` cast anywhere else. `*a` is not one of
//! those places: unsizing is not a dereference, and `explicit_deref_of_array_is_rejected`
//! pins that.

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

/// Indexing goes through `core`'s own `Index` impls, but not through their bodies: both are
/// written in terms of an operation the compiler is expected to perform itself.
#[test]
fn index_array() {
    assert_output(
        r#"
        fn main() {
            let a = [10u32, 20, 30];
            let i = 1;
            let j: usize = 2;
            println!("{}", a[0]);
            println!("{}", a[i]);
            println!("{}", a[j]);
        }
        "#,
        "
        10
        20
        30
        ",
    );
}

#[test]
fn index_slice() {
    assert_output(
        r#"
        fn sum(s: &[u32]) -> u32 {
            let mut total = 0u32;
            let mut i = 0usize;
            while i < 3 {
                total = total + s[i];
                i = i + 1;
            }
            total
        }

        fn main() {
            let a = [10u32, 20, 30];
            println!("{}", sum(&a));
        }
        "#,
        "60",
    );
}

/// Writing through `IndexMut` works for a slice; an array cannot yet, see
/// `array_element_cannot_be_assigned_yet`.
#[test]
fn index_slice_assignment() {
    assert_output(
        r#"
        fn bump(s: &mut [u32]) {
            s[0] = 9;
            s[2] = 7;
        }

        fn main() {
            let mut a = [1u32, 2, 3];
            bump(&mut a);
            println!("{}", a);
        }
        "#,
        "[9, 2, 7]",
    );
}

/// An indexed element is a place, so it can be referenced and indexed again.
#[test]
fn indexed_element_is_a_place() {
    assert_output(
        r#"
        fn show(x: &u32) {
            println!("{}", *x);
        }

        fn main() {
            let a = [10u32, 20, 30];
            show(&a[1]);
            let n = [[1u32, 2], [3, 4]];
            println!("{}", n[1][0]);
        }
        "#,
        "
        20
        3
        ",
    );
}

#[test]
fn index_out_of_bounds() {
    // TODO: support #[track_caller] for better error message
    assert_error!(
        r#"
        fn main() {
            let a = [10u32, 20, 30];
            println!("{}", a[5]);
        }
        "#,
        @"
    Error: index out of bounds: the len is 3 but the index is 5
            ╭─[ core.rs:999:9 ]
            │
            │             Index::index(self as &[T], index)
            │             ────────────────┬────────────────
            │                             ╰────────────────── out of bounds
    ────────╯
    "
    );
}

/// Indexing a slice reports against the indexing expression itself.
#[test]
fn slice_index_out_of_bounds() {
    assert_error!(
        r#"
        fn show(s: &[u32]) {
            println!("{}", s[5]);
        }

        fn main() {
            let a = [10u32, 20, 30];
            show(&a);
        }
        "#,
        @r#"
    Error: index out of bounds: the len is 3 but the index is 5
       ╭─[ main.rs:2:20 ]
       │
     2 │     println!("{}", s[5]);
       │                    ──┬─
       │                      ╰─── out of bounds
    ───╯
    "#
    );
}

/// `<[T; N] as IndexMut<I>>::index_mut` returns `&mut Self::Output`, and an associated type
/// only resolves against an exactly equal self type -- `ImplItemDefinition::Type` carries no
/// impl generics to instantiate with. So the `Output` declared next door on the `Index` impl
/// is out of reach and the impl cannot be resolved at all. Slices are unaffected: their
/// `IndexMut` impl resolves fine. This flips to working once an associated type can be looked
/// up across impls.
#[test]
fn array_element_cannot_be_assigned_yet() {
    assert_error!(
        r#"
        fn main() {
            let mut a = [1u32, 2, 3];
            a[0] = 9;
            println!("{}", a[0]);
        }
        "#,
        @"
    Error: cannot find `Output` in array `[T; N]`
            ╭─[ core.rs:999:9 ]
            │
            │         fn index_mut(&mut self, index: I) -> &mut Self::Output {
            │                                                         ───┬──
            │                                                            ╰──── not found
    ────────╯
    "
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

/// `&a` reaches a `&[T]` parameter on its own, and the length still comes from the array.
#[test]
fn array_coerces_to_slice_argument() {
    assert_output(
        r#"
        fn show(s: &[u32]) {
            println!("{}", s);
        }

        fn show_mut(s: &mut [u32]) {
            println!("{}", s);
        }

        fn main() {
            let a = [1u32, 2];
            let b = [3u32, 4, 5, 6];
            let mut c = [7u32, 8, 9];
            show(&a);
            show(&b);
            show(&[10u32, 11]);
            show_mut(&mut c);
        }
        "#,
        "
        [1, 2]
        [3, 4, 5, 6]
        [10, 11]
        [7, 8, 9]
        ",
    );
}

/// A slice reference is `Copy` like any other, so passing one on does not move the binding.
#[test]
fn slice_reference_is_copy() {
    assert_output(
        r#"
        fn show(s: &[u32]) {
            println!("{}", s);
        }

        fn main() {
            let a = [1u32, 2, 3];
            let s: &[u32] = &a;
            show(s);
            show(s);
        }
        "#,
        "
        [1, 2, 3]
        [1, 2, 3]
        ",
    );
}

/// A `let` with a type is a coercion site too.
#[test]
fn let_ascription_unsizes() {
    assert_output(
        r#"
        fn main() {
            let a = [10u32, 20, 30];
            let s: &[u32] = &a;
            println!("{}", s);
            let mut b = [1u32, 2];
            let m: &mut [u32] = &mut b;
            println!("{}", m);
        }
        "#,
        "
        [10, 20, 30]
        [1, 2]
        ",
    );
}

/// Unsizing is available to the compiler's own searches, never to a `*` the user wrote --
/// `[T; N]` has no `Deref`, and `*a` on an array is not Rust.
#[test]
fn explicit_deref_of_array_is_rejected() {
    assert_error!(
        r#"
        fn main() {
            let a = [1u32, 2, 3];
            let x = *a;
            println!("{}", x);
        }
        "#,
        @"
    Error: array `[u32; 3]` cannot be dereferenced
       ╭─[ main.rs:3:13 ]
       │
     3 │     let x = *a;
       │             ─┬
       │              ╰── not a reference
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
       ╭─[ main.rs:3:23 ]
       │
     3 │     println!("{}", &a as &mut [u32]);
       │                       ─┬
       │                        ╰── an `as` expression can only be used to convert between primitive types or to coerce to a specific trait object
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
       ╭─[ main.rs:3:23 ]
       │
     3 │     println!("{}", &a as *mut [u32]);
       │                       ─┬
       │                        ╰── an `as` expression can only be used to convert between primitive types or to coerce to a specific trait object
    ───╯
    "#
    );
}

#[test]
fn array_as_slice_disallows_shared_ptr_to_mut() {
    assert_error!(
        r#"
        fn main() {
            let a = [10u32, 20, 30];
            println!("{}", &a as *const [u32; 3] as &mut [u32]);
        }
        "#,
        @r#"
    Error: unable to cast from type `*const [u32; 3]` to type `&mut [u32]`
       ╭─[ main.rs:3:42 ]
       │
     3 │     println!("{}", &a as *const [u32; 3] as &mut [u32]);
       │                                          ─┬
       │                                           ╰── an `as` expression can only be used to convert between primitive types or to coerce to a specific trait object
    ───╯
    "#
    );
}

#[test]
fn array_as_slice_disallows_shared_ptr_to_mut_ptr() {
    assert_error!(
        r#"
        fn main() {
            let a = [10u32, 20, 30];
            println!("{}", &a as *const [u32; 3] as *mut [u32]);
        }
        "#,
        @r#"
    Error: unable to cast from type `*const [u32; 3]` to type `*mut [u32]`
       ╭─[ main.rs:3:42 ]
       │
     3 │     println!("{}", &a as *const [u32; 3] as *mut [u32]);
       │                                          ─┬
       │                                           ╰── an `as` expression can only be used to convert between primitive types or to coerce to a specific trait object
    ───╯
    "#
    );
}

#[test]
fn array_as_slice_disallows_ptr_to_ref() {
    assert_error!(
        r#"
        fn main() {
            let a = [10u32, 20, 30];
            println!("{}", &a as *const [u32; 3] as &[u32]);
        }
        "#,
        @r#"
    Error: unable to cast from type `*const [u32; 3]` to type `&[u32]`
       ╭─[ main.rs:3:42 ]
       │
     3 │     println!("{}", &a as *const [u32; 3] as &[u32]);
       │                                          ─┬
       │                                           ╰── an `as` expression can only be used to convert between primitive types or to coerce to a specific trait object
    ───╯
    "#
    );
}

#[test]
fn array_as_slice_disallows_ptr_mut_to_ref() {
    assert_error!(
        r#"
        fn main() {
            let a = [10u32, 20, 30];
            println!("{}", &mut a as *mut [u32; 3] as &[u32]);
        }
        "#,
        @r#"
    Error: unable to cast from type `*mut [u32; 3]` to type `&[u32]`
       ╭─[ main.rs:3:44 ]
       │
     3 │     println!("{}", &mut a as *mut [u32; 3] as &[u32]);
       │                                            ─┬
       │                                             ╰── an `as` expression can only be used to convert between primitive types or to coerce to a specific trait object
    ───╯
    "#
    );
}

#[test]
fn array_as_slice_disallows_ptr_mut_to_ref_mut() {
    assert_error!(
        r#"
        fn main() {
            let a = [10u32, 20, 30];
            println!("{}", &mut a as *mut [u32; 3] as &mut [u32]);
        }
        "#,
        @r#"
    Error: unable to cast from type `*mut [u32; 3]` to type `&mut [u32]`
       ╭─[ main.rs:3:44 ]
       │
     3 │     println!("{}", &mut a as *mut [u32; 3] as &mut [u32]);
       │                                            ─┬
       │                                             ╰── an `as` expression can only be used to convert between primitive types or to coerce to a specific trait object
    ───╯
    "#
    );
}
