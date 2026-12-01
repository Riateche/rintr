//! Fixed-size arrays: `[T; N]` in type position, `[a, b, c]` and `[value; N]` values,
//! and what an array does when it is copied, moved, dropped and printed.
//!
//! Core implements `Index` for `[T; N]` by delegating to `[T]`, so indexing an array is the
//! slice impl at work.

use crate::{assert_error, runner::assert_output};

#[test]
fn array_literal() {
    assert_output(
        r#"
        fn main() {
            let a = [1, 2, 3];
            println!("{:?}", a);
        }
        "#,
        "
        [1, 2, 3]
        ",
    );
}

/// The elements carry no suffix, so their type comes from the annotation.
#[test]
fn element_type_from_annotation() {
    assert_output(
        r#"
        fn main() {
            let a: [u8; 2] = [1, 2];
            println!("{:?}", a);
            let b: [i64; 3] = [-1, 0, 1];
            println!("{:?}", b);
        }
        "#,
        "
        [1, 2]
        [-1, 0, 1]
        ",
    );
}

/// No annotation and no suffix anywhere: the elements fall back to `i32` together.
#[test]
fn element_type_from_fallback() {
    assert_output(
        r#"
        fn main() {
            let a = [1, 2, 3];
            println!("{:?}", a);
            println!("{}", core::mem::size_of::<[i32; 3]>());
        }
        "#,
        "
        [1, 2, 3]
        12
        ",
    );
}

#[test]
fn repeat_expression() {
    assert_output(
        r#"
        fn main() {
            let a = [7; 4];
            println!("{:?}", a);
            let b: [u32; 3] = [1; 3];
            println!("{:?}", b);
        }
        "#,
        "
        [7, 7, 7, 7]
        [1, 1, 1]
        ",
    );
}

#[test]
fn empty_array() {
    assert_output(
        r#"
        fn main() {
            let a: [u32; 0] = [];
            println!("{:?}", a);
            println!("{}", core::mem::size_of::<[u32; 0]>());
        }
        "#,
        "
        []
        0
        ",
    );
}

/// A zero-sized element means every element sits at the same offset, and the array is
/// zero-sized too.
#[test]
fn zero_sized_elements() {
    assert_output(
        r#"
        fn main() {
            let a = [(); 3];
            println!("{:?}", a);
            println!("{}", core::mem::size_of::<[(); 3]>());
        }
        "#,
        "
        [(), (), ()]
        0
        ",
    );
}

#[test]
fn nested_arrays() {
    assert_output(
        r#"
        fn main() {
            let a = [[1u8, 2], [3, 4]];
            println!("{:?}", a);
            let b = [[1u8; 2]; 3];
            println!("{:?}", b);
            println!("{}", core::mem::size_of::<[[u8; 3]; 4]>());
        }
        "#,
        "
        [[1, 2], [3, 4]]
        [[1, 1], [1, 1], [1, 1]]
        12
        ",
    );
}

/// An array nested in a tuple and a tuple nested in an array.
#[test]
fn arrays_and_tuples_nest_both_ways() {
    assert_output(
        r#"
        fn main() {
            let a = [(1, true), (2, false)];
            println!("{:?}", a);
            let b: (u8, [u16; 2]) = (1, [2, 3]);
            println!("{:?}", b);
        }
        "#,
        "
        [(1, true), (2, false)]
        (1, [2, 3])
        ",
    );
}

/// `[T; N]` wherever a type can be written.
#[test]
fn array_in_type_positions() {
    assert_output(
        r#"
        struct Holder {
            values: [u8; 2],
        }

        struct Wrapper<T>(T);

        fn identity(a: [u8; 3]) -> [u8; 3] {
            a
        }

        fn main() {
            println!("{:?}", identity([1, 2, 3]));

            let h = Holder { values: [4, 5] };
            println!("{:?}", h.values);

            let w: Wrapper<[u8; 2]> = Wrapper([6, 7]);
            println!("{:?}", w.0);

            let o: Option<[i32; 2]> = Some([8, 9]);
            match o {
                Some(values) => println!("{:?}", values),
                None => println!("{}", 0),
            }
        }
        "#,
        "
        [1, 2, 3]
        [4, 5]
        [6, 7]
        [8, 9]
        ",
    );
}

/// The length is an ordinary const generic argument, inferred from the argument at one call
/// site and given by turbofish at the other.
#[test]
fn const_generic_length() {
    assert_output(
        r#"
        fn show<const N: usize>(a: [u32; N]) {
            println!("{:?}", a);
            println!("{}", N);
        }

        fn repeat<const N: usize>() -> [u8; N] {
            [7; N]
        }

        fn main() {
            show([1, 2, 3]);
            show([9; 2]);
            println!("{:?}", repeat::<4>());
        }
        "#,
        "
        [1, 2, 3]
        3
        [9, 9]
        2
        [7, 7, 7, 7]
        ",
    );
}

/// An array of `Copy` elements is `Copy`, so binding it and passing it leave the original
/// usable. There is no `impl Copy for [T; N]` to be found for a concrete element type, so
/// this is decided structurally -- which is also what satisfies a `T: Copy` bound.
#[test]
fn array_of_copy_elements_is_copy() {
    assert_output(
        r#"
        fn take(a: [u8; 3]) {
            println!("{:?}", a);
        }

        fn identity<T: Copy>(x: T) -> T {
            x
        }

        fn main() {
            let a = [1, 2, 3];
            let b = a;
            take(a);
            println!("{:?}", a);
            println!("{:?}", b);
            println!("{:?}", identity(a));
        }
        "#,
        "
        [1, 2, 3]
        [1, 2, 3]
        [1, 2, 3]
        [1, 2, 3]
        ",
    );
}

/// An array of non-`Copy` elements moves. The callee owns it, so the elements are dropped
/// there and the caller has nothing left to drop.
#[test]
fn array_of_non_copy_elements_moves() {
    assert_output(
        r#"
        struct S(u32);

        impl Drop for S {
            fn drop(&mut self) {
                println!("{}", self.0);
            }
        }

        fn take(a: [S; 2]) {
            println!("{}", 50);
        }

        fn main() {
            let a = [S(1), S(2)];
            take(a);
            println!("{}", 99);
        }
        "#,
        "
        50
        1
        2
        99
        ",
    );
}

/// Elements are dropped in index order when the array goes out of scope.
#[test]
fn array_elements_are_dropped_in_order() {
    assert_output(
        r#"
        struct S(u32);

        impl Drop for S {
            fn drop(&mut self) {
                println!("{}", self.0);
            }
        }

        fn main() {
            let a = [S(1), S(2), S(3)];
            println!("{}", 0);
        }
        "#,
        "
        0
        1
        2
        3
        ",
    );
}

/// `assert_eq!` compares rendered values, so it works on arrays without a `PartialEq` impl.
#[test]
fn assert_eq_on_arrays() {
    assert_output(
        r#"
        fn main() {
            assert_eq!([1, 2], [1, 2]);
            println!("{}", 1);
        }
        "#,
        "
        1
        ",
    );
}

#[test]
fn length_mismatch() {
    assert_error!(
        r#"
        fn main() {
            let a: [u32; 4] = [1, 2, 3];
            println!("{:?}", a);
        }
        "#,
        rustc: [
            "mismatched types",
            "expected an array with a size of 4, found one with a size of 3",
        ],
        @"
    Error: type mismatch: expected `[u32; 4]`, provided `[u32; 3]`
       ╭─[ main.rs:2:23 ]
       │
     2 │     let a: [u32; 4] = [1, 2, 3];
       │            ────┬───   ────┬────
       │                │          ╰────── expected `4`, provided `3`
       │                │
       │                ╰───────────────── expected due to this
    ───╯
    "
    );
}

#[test]
fn mixed_element_types() {
    assert_error!(
        r#"
        fn main() {
            let a = [1u32, 2u64];
            println!("{:?}", a);
        }
        "#,
        rustc: [
            "mismatched types",
            "expected `u32`, found `u64`",
        ],
        @"
    Error: type mismatch: expected `u32`, provided `u64`
       ╭─[ main.rs:2:20 ]
       │
     2 │     let a = [1u32, 2u64];
       │                    ──┬─
       │                      ╰─── type mismatch
    ───╯
    "
    );
}

/// Nothing says what the elements are, so the type stays `[_; 0]`.
#[test]
fn empty_array_without_annotation() {
    assert_error!(
        r#"
        fn main() {
            let a = [];
        }
        "#,
        rustc: "type annotations needed for `[_; 0]`",
        @"
    Error: type annotations needed: cannot infer the type of this expression
       ╭─[ main.rs:2:13 ]
       │
     2 │     let a = [];
       │             ─┬
       │              ╰── cannot infer type
    ───╯
    "
    );
}

#[test]
fn length_must_be_usize() {
    assert_error!(
        r#"
        fn main() {
            let a: [u32; 4u8] = [1, 1, 1, 1];
            println!("{}", a);
        }
        "#,
        rustc: [
            "mismatched types",
            "expected `usize`, found `u8`",
        ],
        @"
    Error: expected type `usize`, provided `u8`
       ╭─[ main.rs:2:18 ]
       │
     2 │     let a: [u32; 4u8] = [1, 1, 1, 1];
       │                  ─┬─
       │                   ╰─── type mismatch
    ───╯
    "
    );
}

#[test]
fn repeated_value_must_be_copy() {
    assert_error!(
        r#"
        struct S(u32);

        fn main() {
            let a = [S(1); 3];
            println!("{}", 1);
        }
        "#,
        rustc: "the trait bound `S: Copy` is not satisfied",
        @"
    Error: the trait bound `crate::S: core::marker::Copy` is not satisfied
       ╭─[ main.rs:4:14 ]
       │
     4 │     let a = [S(1); 3];
       │              ──┬─
       │                ╰─── trait bound not satisfied
    ───╯
    "
    );
}

#[test]
fn array_has_no_fields() {
    assert_error!(
        r#"
        fn main() {
            let a = [1, 2];
            println!("{}", a.0);
        }
        "#,
        rustc: "no field `0` on type `[{integer}; 2]`",
        @r#"
    Error: array `[{integer}; 2]` doesn't have fields
       ╭─[ main.rs:3:20 ]
       │
     3 │     println!("{}", a.0);
       │                    ┬
       │                    ╰── invalid field access
    ───╯
    "#
    );
}

/// Core's `impl<T, I, const N: usize> Index<I> for [T; N]` delegates to `[T]`, and the
/// `usize` index comes from that impl.
#[test]
fn array_indexing() {
    assert_output(
        r#"
        fn main() {
            let a = [1, 2, 3];
            println!("{}", a[0]);
            println!("{}", a[2]);
        }
        "#,
        "
        1
        3
        ",
    );
}

/// The index is a `usize` because the impl says so, even when it is a binding that has
/// nothing else to settle its own type.
#[test]
fn array_index_from_binding() {
    assert_output(
        r#"
        fn main() {
            let a = [10, 20, 30];
            let i = 1;
            println!("{}", a[i]);
        }
        "#,
        "20",
    );
}
