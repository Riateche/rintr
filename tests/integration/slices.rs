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
            println!("{:?}", &a as &[u32]);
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
            println!("{:?}", s);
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
            println!("{:?}", s);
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
            println!("{:?}", s);
        }

        fn show(s: &[u32]) {
            println!("{:?}", s);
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
            println!("{:?}", s);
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
        #[derive(Debug)]
        struct P {
            x: u32,
            y: u8,
        }

        fn show(s: &[P]) {
            println!("{:?}", s);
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
            println!("{:?}", s);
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
            println!("{:?}", s);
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
            println!("{:?}", a);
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
        rustc: "this operation will panic at runtime",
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
        rustc: "index out of bounds: the len is 3 but the index is 5",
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

/// Writing to an array element goes through core's `IndexMut for [T; N]`, whose
/// `fn index_mut(..) -> &mut Self::Output` names the `Output` of the `Index` impl next
/// door, reached through the supertrait `IndexMut<Idx>: Index<Idx>`.
#[test]
fn array_element_assignment() {
    assert_output(
        r#"
        fn main() {
            let mut a = [1, 2, 3];
            a[0] = 9;
            a[2] += 10;
            let i = 1;
            a[i] = a[0];
            println!("{:?}", a);
        }
        "#,
        "[9, 9, 13]",
    );
}

/// An array element is a place, whichever way the array is reached and whether it is read
/// or written.
#[test]
fn array_element_is_a_mutable_place() {
    assert_output(
        r#"
        fn main() {
            let mut a = [1, 2, 3];
            let r = &mut a[0];
            *r = 9;
            let s = &mut a;
            s[1] = 8;
            println!("{:?}", a);
        }
        "#,
        "[9, 8, 3]",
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
        rustc: "the size for values of type `[u32]` cannot be known at compilation time",
        @r#"
    Error: the size for values of type `[u32]` cannot be known at compilation time
            ╭─[ main.rs:2:38 ]
            │
          2 │     println!("{}", core::mem::size_of::<[u32]>());
            │                                      ────┬────
            │                                          ╰────── doesn't have a size known at compile-time
            │
            ├─[ core.rs:999:9 ]
            │
            │     pub const fn size_of<T>() -> usize { <T as SizedTypeProperties>::SIZE }
            │                          ┬
            │                          ╰── trait bound introduced here
    ────────╯
    "#
    );
}

/// The length lives in the pointer, so it survives an element with no size at all -- which
/// is why following a pointer to a slice produces a `[T; n]` place rather than a `[T]` one.
#[test]
fn zero_sized_elements() {
    assert_output(
        r#"
        #[derive(Debug)]
        struct U;

        fn show(s: &[()]) {
            println!("{:?}", s);
        }

        fn show_u(s: &[U]) {
            println!("{:?}", s);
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
            println!("{:?}", s);
        }

        fn show_mut(s: &mut [u32]) {
            println!("{:?}", s);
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
            println!("{:?}", s);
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
            println!("{:?}", s);
            let mut b = [1u32, 2];
            let m: &mut [u32] = &mut b;
            println!("{:?}", m);
        }
        "#,
        "
        [10, 20, 30]
        [1, 2]
        ",
    );
}

/// Reaching a slice pointer is one coercion, not two: `&mut [T; N]` becomes `*mut [T]`
/// directly, with no pointer to the array in between. A raw pointer unsizes the same way a
/// reference does, and may lose `mut` while it is at it.
#[test]
fn array_reference_unsizes_to_slice_pointer() {
    assert_output(
        r#"
        fn show(p: *const [u8]) {
            unsafe {
                println!("{:?}", &*p);
            }
        }

        fn main() {
            let mut a = [1u8, 2, 3];
            let w: *mut [u8] = &mut a;
            unsafe {
                println!("{:?}", &*w);
                (*w)[0] = 9;
            }
            println!("{}", a[0]);
            println!("{}", w.is_null());

            let c: *const [u8] = &a;
            unsafe {
                println!("{:?}", &*c);
            }

            // An argument is a coercion site too, from a reference and from a pointer.
            show(&a);
            show(w);

            // `*mut [T; N]` reaches both slice pointers.
            let p: *mut [u8; 3] = &mut a;
            let thin_to_wide: *mut [u8] = p;
            let weakened: *const [u8] = p;
            unsafe {
                println!("{:?}", &*thin_to_wide);
                println!("{:?}", &*weakened);
            }
        }
        "#,
        "
        [1, 2, 3]
        9
        false
        [9, 2, 3]
        [9, 2, 3]
        [9, 2, 3]
        [9, 2, 3]
        [9, 2, 3]
        ",
    );
}

/// A coercion never grants access the source did not have: it cannot hand out a mutable
/// pointer to a shared reference's target, nor add `mut` back to a `*const`.
#[test]
fn unsizing_to_a_pointer_does_not_grant_mutability() {
    assert_error!(
        r#"
        fn main() {
            let a = [1u8, 2, 3];
            let w: *mut [u8] = &a;
            println!("{}", 1);
        }
        "#,
        rustc: [
            "mismatched types",
            "types differ in mutability",
        ],
        @"
    Error: type mismatch: expected `*mut [u8]`, provided `&[u8; 3]`
       ╭─[ main.rs:3:24 ]
       │
     3 │     let w: *mut [u8] = &a;
       │            ────┬────   ─┬
       │                │        ╰── type mismatch
       │                │
       │                ╰─────────── expected due to this
    ───╯
    "
    );
}

#[test]
fn const_slice_pointer_does_not_regain_mutability() {
    assert_error!(
        r#"
        fn main() {
            let mut a = [1u8, 2, 3];
            let c: *const [u8; 3] = &mut a;
            let w: *mut [u8] = c;
            println!("{}", 1);
        }
        "#,
        rustc: [
            "mismatched types",
            "types differ in mutability",
        ],
        @"
    Error: type mismatch: expected `*mut [u8]`, provided `*const [u8; 3]`
       ╭─[ main.rs:4:24 ]
       │
     4 │     let w: *mut [u8] = c;
       │            ────┬────   ┬
       │                │       ╰── type mismatch
       │                │
       │                ╰────────── expected due to this
    ───╯
    "
    );
}

/// The element type still has to match: unsizing renames the length, not the items.
#[test]
fn unsizing_to_a_pointer_keeps_the_element_type() {
    assert_error!(
        r#"
        fn main() {
            let a = [1u8, 2, 3];
            let w: *const [u16] = &a;
            println!("{}", 1);
        }
        "#,
        rustc: [
            "mismatched types",
            "expected `*const [u16]`, found `&[u8; 3]`",
        ],
        @"
    Error: type mismatch: expected `*const [u16]`, provided `&[u8; 3]`
       ╭─[ main.rs:3:27 ]
       │
     3 │     let w: *const [u16] = &a;
       │            ──────┬─────   ─┬
       │                  │         ╰── type mismatch
       │                  │
       │                  ╰──────────── expected due to this
    ───╯
    "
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
        rustc: "type `[u32; 3]` cannot be dereferenced",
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
            println!("{:?}", &a as &mut [u32]);
        }
        "#,
        rustc: "non-primitive cast: `&[u32; 3]` as `&mut [u32]`",
        @r#"
    Error: unable to cast from type `&[u32; 3]` to type `&mut [u32]`
       ╭─[ main.rs:3:25 ]
       │
     3 │     println!("{:?}", &a as &mut [u32]);
       │                         ─┬
       │                          ╰── a shared reference cannot be cast to a mutable reference or pointer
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
            println!("{:?}", &a as *mut [u32]);
        }
        "#,
        rustc: "casting `&[u32; 3]` as `*mut [u32]` is invalid",
        @r#"
    Error: unable to cast from type `&[u32; 3]` to type `*mut [u32]`
       ╭─[ main.rs:3:25 ]
       │
     3 │     println!("{:?}", &a as *mut [u32]);
       │                         ─┬
       │                          ╰── a shared reference cannot be cast to a mutable reference or pointer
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
            println!("{:?}", &a as *const [u32; 3] as &mut [u32]);
        }
        "#,
        rustc: "non-primitive cast: `*const [u32; 3]` as `&mut [u32]`",
        @r#"
    Error: unable to cast from type `*const [u32; 3]` to type `&mut [u32]`
       ╭─[ main.rs:3:44 ]
       │
     3 │     println!("{:?}", &a as *const [u32; 3] as &mut [u32]);
       │                                            ─┬
       │                                             ╰── a raw pointer cannot be cast to a reference; dereference it instead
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
            println!("{:?}", &a as *const [u32; 3] as *mut [u32]);
        }
        "#,
        rustc: "cannot cast thin pointer `*const [u32; 3]` to wide pointer `*mut [u32]`",
        @r#"
    Error: unable to cast from type `*const [u32; 3]` to type `*mut [u32]`
       ╭─[ main.rs:3:44 ]
       │
     3 │     println!("{:?}", &a as *const [u32; 3] as *mut [u32]);
       │                                            ─┬
       │                                             ╰── cannot cast a thin pointer to a wide one: the element count has nowhere to come from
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
            println!("{:?}", &a as *const [u32; 3] as &[u32]);
        }
        "#,
        rustc: "non-primitive cast: `*const [u32; 3]` as `&[u32]`",
        @r#"
    Error: unable to cast from type `*const [u32; 3]` to type `&[u32]`
       ╭─[ main.rs:3:44 ]
       │
     3 │     println!("{:?}", &a as *const [u32; 3] as &[u32]);
       │                                            ─┬
       │                                             ╰── a raw pointer cannot be cast to a reference; dereference it instead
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
            println!("{:?}", &mut a as *mut [u32; 3] as &[u32]);
        }
        "#,
        rustc: "non-primitive cast: `*mut [u32; 3]` as `&[u32]`",
        @r#"
    Error: unable to cast from type `*mut [u32; 3]` to type `&[u32]`
       ╭─[ main.rs:3:46 ]
       │
     3 │     println!("{:?}", &mut a as *mut [u32; 3] as &[u32]);
       │                                              ─┬
       │                                               ╰── a raw pointer cannot be cast to a reference; dereference it instead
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
            println!("{:?}", &mut a as *mut [u32; 3] as &mut [u32]);
        }
        "#,
        rustc: "non-primitive cast: `*mut [u32; 3]` as `&mut [u32]`",
        @r#"
    Error: unable to cast from type `*mut [u32; 3]` to type `&mut [u32]`
       ╭─[ main.rs:3:46 ]
       │
     3 │     println!("{:?}", &mut a as *mut [u32; 3] as &mut [u32]);
       │                                              ─┬
       │                                               ╰── a raw pointer cannot be cast to a reference; dereference it instead
    ───╯
    "#
    );
}

/// The slice itself is the indexed place, with no reference to step through first.
#[test]
fn index_slice_directly() {
    assert_output(
        r#"
        fn show(s: &[i32]) {
            println!("{}", (*s)[0]);
        }

        fn bump(s: &mut [i32]) {
            (*s)[2] = 7;
        }

        fn main() {
            let mut a = [1, 2, 3];
            show(&a);
            bump(&mut a);
            println!("{:?}", a);
        }
        "#,
        "
        1
        [1, 2, 7]
        ",
    );
}

/// An impl for `[T]` is registered under the key its parameter erases to, so the method
/// lookup for a `&[u8]` receiver has to search that key as well as `[u8]`'s own.
#[test]
fn generic_trait_impl_for_slice_is_found_by_method_call() {
    assert_output(
        r#"
        trait Count {
            fn count(&self) -> usize;
        }

        impl<T> Count for [T] {
            fn count(&self) -> usize {
                self.len()
            }
        }

        fn main() {
            let a = [1u8, 2u8];
            let s: &[u8] = &a;
            println!("{}", s.count());
        }
        "#,
        "2",
    );
}

/// Indexing by a range runs `core`'s own `SliceIndex` impl for it. Only the forms whose impl
/// can run today are here: see `index_by_remaining_ranges`.
#[test]
fn index_by_ranges() {
    assert_output(
        r#"
        fn show(s: &[u32]) {
            println!("{}", s.len());
            if s.len() > 0 {
                println!("{}", s[0]);
            }
        }

        fn main() {
            let a = [10u32, 20, 30, 40];
            show(&a[..]);
            show(&a[2..]);
            show(&a[1..=2]);
            show(&a[4..]);
            let s: &[u32] = &a;
            show(&s[3..]);
            show(&s[1..=3][1..]);
            let start: usize = 1;
            show(&s[start..]);
        }
        "#,
        "
        4
        10
        2
        30
        2
        20
        0
        1
        40
        2
        30
        3
        20
        ",
    );
}

#[test]
fn mutable_subslice() {
    assert_output(
        r#"
        fn fill(s: &mut [u32], value: u32) {
            let mut i = 0;
            while i < s.len() {
                s[i] = value;
                i += 1;
            }
        }

        fn main() {
            let mut a = [0u32; 5];
            fill(&mut a[3..], 7);
            fill(&mut a[1..=1], 2);
            a[..][0] = 1;
            println!("{}", a[0]);
            println!("{}", a[1]);
            println!("{}", a[2]);
            println!("{}", a[4]);
        }
        "#,
        "
        1
        2
        0
        7
        ",
    );
}

#[test]
fn subslice_of_zero_sized_elements() {
    assert_output(
        r#"
        fn main() {
            let a = [(), (), ()];
            println!("{}", a[1..].len());
        }
        "#,
        "
        2
        ",
    );
}

/// `a..b` goes through `<Range<usize> as SliceIndex<[T]>>::index`, which `core` writes with
/// a let chain.
#[test]
fn index_by_range() {
    assert_output(
        r#"
        fn main() {
            let a = [10u32, 20, 30, 40];
            let s = &a[1..3];
            println!("{}", s.len());
            println!("{}", s[0]);
            println!("{}", s[1]);
        }
        "#,
        "
        2
        20
        30
        ",
    );
}

/// What stops the remaining forms, all inside `core`:
/// - `..b` and `..=b` -- their impls call `(0..self.end).index(slice)`, and that method
///   call is not resolved: `Range<usize>` implements both `SliceIndex<[T]>` and
///   `SliceIndex<str>`, and choosing by the argument fails when the method returns
///   `&Self::Output` inside a generic function.
/// - An out-of-range start goes to a panic path that needs the `const_eval_select`
///   intrinsic.
#[test]
#[ignore]
fn index_by_remaining_ranges() {
    assert_output(
        r#"
        fn main() {
            let a = [10u32, 20, 30, 40];
            println!("{}", a[..2].len());
            println!("{}", a[..=2].len());
        }
        "#,
        "
        2
        3
        ",
    );
}
