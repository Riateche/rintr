//! Slice patterns: `[a, b]`, `[first, .., last]` and `[head, tail @ ..]`, matching arrays
//! by value and slices through a place such as `*s`.
//!
//! Matching a `&[T]` directly, with the bindings borrowing, is in `binding_modes.rs`.

use crate::{assert_error, runner::assert_output};

#[test]
fn array_destructuring() {
    assert_output(
        r#"
        fn main() {
            let [a, b, c] = [1, 2, 3];
            println!("{} {} {}", a, b, c);
            let [x] = [7_u8];
            println!("{}", x);
            let []: [i32; 0] = [];
        }
        "#,
        "
        1 2 3
        7
        ",
    );
}

// The literals take the element type, and elements after `..` are counted from the end.
#[test]
fn match_on_array() {
    assert_output(
        r#"
        fn f(a: [u8; 3]) -> u32 {
            match a {
                [0, x, 0] => x as u32,
                [255, ..] => 100,
                [.., 9] => 200,
                [first, .., last] => first as u32 * 10 + last as u32,
            }
        }
        fn main() {
            println!("{}", f([0, 5, 0]));
            println!("{}", f([255, 5, 9]));
            println!("{}", f([1, 5, 9]));
            println!("{}", f([1, 5, 2]));
            println!("{}", f([0, 5, 2]));
        }
        "#,
        "
        5
        100
        200
        12
        2
        ",
    );
}

#[test]
fn rest_binding_takes_a_subarray() {
    assert_output(
        r#"
        fn main() {
            let a = [1, 2, 3, 4, 5];
            let [head, rest @ ..] = a;
            println!("{} {} {} {}", head, rest.len(), rest[0], rest[3]);
            let [init @ .., last] = a;
            println!("{} {} {} {}", last, init.len(), init[0], init[3]);
            let [x, mid @ .., y] = a;
            println!("{} {} {} {} {}", x, y, mid.len(), mid[0], mid[2]);
            let [_, _, _, _, _, empty @ ..] = a;
            println!("{}", empty.len());
            let [all @ ..] = a;
            println!("{} {}", all.len(), all[4]);
        }
        "#,
        "
        1 4 2 5
        5 4 1 4
        1 5 3 2 4
        0
        5 5
        ",
    );
}

#[test]
fn ref_bindings_borrow_array_elements() {
    assert_output(
        r#"
        fn main() {
            let mut a = [1, 2, 3, 4];
            {
                let [ref mut first, ref mut rest @ ..] = a;
                *first = 10;
                rest[2] = 40;
            }
            let [ref first, _, ref tail @ ..] = a;
            println!("{} {} {} {}", first, tail.len(), tail[0], tail[1]);
        }
        "#,
        "
        10 2 3 40
        ",
    );
}

#[test]
fn match_on_slice_dispatches_on_length() {
    assert_output(
        r#"
        fn describe(s: &[i32]) {
            match *s {
                [] => println!("empty"),
                [x] => println!("one {}", x),
                [x, y] => println!("two {} {}", x, y),
                [first, .., last] => println!("many {} {}", first, last),
            }
        }
        fn main() {
            let a = [1, 2, 3, 4];
            describe(&a[..0]);
            describe(&a[..1]);
            describe(&a[1..3]);
            describe(&a[1..]);
            describe(&a);
        }
        "#,
        "
        empty
        one 1
        two 2 3
        many 2 4
        many 1 4
        ",
    );
}

#[test]
fn rest_binding_of_slice_is_a_slice() {
    assert_output(
        r#"
        fn sum(s: &[i32]) -> i32 {
            match *s {
                [] => 0,
                [head, ref tail @ ..] => head + sum(tail),
            }
        }
        fn main() {
            let a = [1, 2, 3, 4, 5];
            println!("{}", sum(&a));
            let s: &[i32] = &a;
            if let [ref init @ .., last] = *s {
                println!("{} {} {}", last, init.len(), init[3]);
            }
            if let [x, ref mid @ .., y] = *s {
                println!("{} {} {} {} {}", x, y, mid.len(), mid[0], mid[2]);
            }
            if let [_, _, _, _, _, ref empty @ ..] = *s {
                println!("{}", empty.len());
            }
        }
        "#,
        "
        15
        5 4 4
        1 5 3 2 4
        0
        ",
    );
}

#[test]
fn ref_mut_bindings_write_through_slice() {
    assert_output(
        r#"
        fn bump(s: &mut [i32]) {
            if let [ref mut first, ref mut rest @ ..] = *s {
                *first += 100;
                rest[1] += 1000;
            }
        }
        fn main() {
            let mut a = [1, 2, 3];
            bump(&mut a);
            println!("{} {} {}", a[0], a[1], a[2]);
        }
        "#,
        "
        101 2 1003
        ",
    );
}

#[test]
fn slice_pattern_in_if_let_and_let_else() {
    assert_output(
        r#"
        fn pair(s: &[u8]) -> u32 {
            let [a, b] = *s else {
                return 0;
            };
            a as u32 * 10 + b as u32
        }
        fn starts_with_one(s: &[u8]) -> bool {
            if let [1, ..] = *s { true } else { false }
        }
        fn main() {
            let a: [u8; 3] = [4, 2, 1];
            println!("{}", pair(&a[..2]));
            println!("{}", pair(&a));
            println!("{}", starts_with_one(&a[2..]));
            println!("{}", starts_with_one(&a[1..]));
            println!("{}", starts_with_one(&a[..0]));
        }
        "#,
        "
        42
        0
        true
        false
        false
        ",
    );
}

// A zero-sized element leaves no bytes to count, so the length has to come from the
// reference: directly, through an or-pattern, and through `name @`.
#[test]
fn slice_of_zero_sized_elements() {
    assert_output(
        r#"
        fn count(s: &[()]) -> usize {
            match *s {
                [] => 0,
                [_] => 1,
                [_, ref rest @ ..] => 1 + rest.len(),
            }
        }
        fn class(s: &[()]) -> usize {
            match *s {
                [] | [_] => 10,
                ref all @ ([_, _] | [_, _, _]) => 20 + all.len(),
                [.., ref last] => {
                    let _: &() = last;
                    30
                }
            }
        }
        fn main() {
            let a = [(); 5];
            println!(
                "{} {} {} {}",
                count(&a[..0]),
                count(&a[..1]),
                count(&a[..3]),
                count(&a)
            );
            println!(
                "{} {} {} {} {}",
                class(&a[..0]),
                class(&a[..1]),
                class(&a[..2]),
                class(&a[..3]),
                class(&a)
            );
        }
        "#,
        "
        0 1 3 5
        10 10 22 23 30
        ",
    );
}

#[test]
fn binding_whole_slice_by_ref() {
    assert_output(
        r#"
        fn f(s: &[i32]) -> usize {
            match *s {
                ref all @ [1, ..] => all.len(),
                ref other => other.len() + 100,
            }
        }
        fn main() {
            println!("{} {}", f(&[1, 2, 3]), f(&[2, 3]));
        }
        "#,
        "
        3 102
        ",
    );
}

#[test]
fn nested_patterns_in_slice_pattern() {
    assert_output(
        r#"
        fn f(a: [Option<i32>; 2]) -> i32 {
            match a {
                [Some(x), None] => x,
                [None, Some(y)] => y * 2,
                [Some(1 | 2), Some(y)] => y * 100,
                [x @ Some(_), _] => x.unwrap() + 1000,
                [None, None] => 0,
            }
        }
        fn main() {
            let [(a, b), (c, _)] = [(1, 2), (3, 4)];
            println!("{} {} {}", a, b, c);
            let [[p, q], [r, s]]: [[i32; 2]; 2] = [[1, 2], [3, 4]];
            println!("{} {} {} {}", p, q, r, s);
            let ([x, ..], y) = ([5, 6, 7], 8);
            println!("{} {}", x, y);
            println!("{}", f([Some(7), None]));
            println!("{}", f([None, Some(7)]));
            println!("{}", f([Some(2), Some(7)]));
            println!("{}", f([Some(3), Some(7)]));
            println!("{}", f([None, None]));
        }
        "#,
        "
        1 2 3
        1 2 3 4
        5 8
        7
        14
        700
        1003
        0
        ",
    );
}

#[test]
fn slice_pattern_in_function_argument() {
    assert_output(
        r#"
        fn f([a, b]: [i32; 2], [first, rest @ ..]: [i32; 3]) -> i32 {
            a * b + first + rest[1]
        }
        fn main() {
            println!("{}", f([2, 3], [10, 20, 30]));
        }
        "#,
        "
        46
        ",
    );
}

// Each element moved out belongs to its binding from then on; the ones left behind are
// still dropped with the array.
#[test]
fn slice_pattern_moves_elements_out() {
    assert_output(
        r#"
        struct D(u32);
        impl Drop for D {
            fn drop(&mut self) {
                println!("drop {}", self.0);
            }
        }
        fn main() {
            {
                let a = [D(1), D(2), D(3)];
                let [x, _, _] = a;
                println!("moved {}", x.0);
            }
            println!("--");
            {
                let a = [D(4), D(5), D(6)];
                let [_, .., last] = a;
                println!("moved {}", last.0);
            }
            println!("--");
            {
                let a = [D(7), D(8), D(9)];
                let [first, ref second, _] = a;
                println!("moved {} borrowed {}", first.0, second.0);
            }
        }
        "#,
        "
        moved 1
        drop 1
        drop 2
        drop 3
        --
        moved 6
        drop 6
        drop 4
        drop 5
        --
        moved 7 borrowed 8
        drop 7
        drop 8
        drop 9
        ",
    );
}

#[test]
fn rest_binding_moves_elements_out() {
    assert_output(
        r#"
        struct D(u32);
        impl Drop for D {
            fn drop(&mut self) {
                println!("drop {}", self.0);
            }
        }
        fn main() {
            {
                let a = [D(1), D(2), D(3)];
                let [x, rest @ ..] = a;
                println!("moved {} {} {}", x.0, rest[0].0, rest[1].0);
            }
            println!("--");
            {
                let a = [D(4), D(5), D(6), D(7)];
                let [_, mid @ .., _] = a;
                println!("moved {} {}", mid[0].0, mid[1].0);
            }
        }
        "#,
        "
        moved 1 2 3
        drop 2
        drop 3
        drop 1
        --
        moved 5 6
        drop 5
        drop 6
        drop 7
        drop 4
        ",
    );
}

// What is left of an array is dropped in pieces, last piece first: an element some pattern
// can move out is a piece of its own, and so is each run of elements between those. This
// holds even when the move did not happen, as in the last two blocks.
#[test]
fn partially_moved_array_drop_order() {
    assert_output(
        r#"
        struct D(u32);
        impl Drop for D {
            fn drop(&mut self) {
                println!("drop {}", self.0);
            }
        }
        struct S {
            before: D,
            array: [D; 4],
            after: D,
        }
        fn array() -> [D; 4] {
            [D(1), D(2), D(3), D(4)]
        }
        fn conditional(take: bool) {
            let a = array();
            if take {
                let [_x, _y, ..] = a;
                println!("taken");
            }
            println!("end");
        }
        fn in_struct(take: bool) {
            let s = S {
                before: D(10),
                array: array(),
                after: D(20),
            };
            if take {
                let [_, _x, ..] = s.array;
                println!("taken");
            }
            println!("end");
        }
        fn main() {
            {
                let a = array();
                let [_, _, _x, _] = a;
                println!("one");
            }
            {
                let a = array();
                let [_, _x, _y, _] = a;
                println!("two");
            }
            {
                let a = array();
                let [_x, _, _, _y] = a;
                println!("ends");
            }
            conditional(true);
            conditional(false);
            in_struct(true);
            in_struct(false);
        }
        "#,
        "
        one
        drop 3
        drop 4
        drop 1
        drop 2
        two
        drop 3
        drop 2
        drop 4
        drop 1
        ends
        drop 4
        drop 1
        drop 2
        drop 3
        taken
        drop 2
        drop 1
        end
        drop 3
        drop 4
        end
        drop 3
        drop 4
        drop 2
        drop 1
        taken
        drop 2
        end
        drop 10
        drop 3
        drop 4
        drop 1
        drop 20
        end
        drop 10
        drop 3
        drop 4
        drop 2
        drop 1
        drop 20
        ",
    );
}

#[test]
fn array_pattern_length_mismatch() {
    assert_error!(
        r#"
        fn main() {
            let array: [i32; 3] = [1, 2, 3];
            let [a, b] = array;
            println!("{} {}", a, b);
        }
        "#,
        rustc: fail,
        @"
    Error: pattern requires 2 elements but array has 3
       ╭─[ main.rs:3:9 ]
       │
     3 │     let [a, b] = array;
       │         ───┬──
       │            ╰──── the matched value has type `[i32; 3]`
    ───╯
    "
    );
}

#[test]
fn array_pattern_with_rest_requires_too_many_elements() {
    assert_error!(
        r#"
        fn main() {
            let array: [i32; 2] = [1, 2];
            let [a, b, c, ..] = array;
            println!("{} {} {}", a, b, c);
        }
        "#,
        rustc: fail,
        @"
    Error: pattern requires at least 3 elements but array has 2
       ╭─[ main.rs:3:9 ]
       │
     3 │     let [a, b, c, ..] = array;
       │         ──────┬──────
       │               ╰──────── the matched value has type `[i32; 2]`
    ───╯
    "
    );
}

#[test]
fn rest_used_twice_in_slice_pattern() {
    assert_error!(
        r#"
        fn main() {
            let [a, .., b, ..] = [1, 2, 3];
            println!("{} {}", a, b);
        }
        "#,
        rustc: fail,
        @"
    Error: `..` can only be used once per slice pattern
       ╭─[ main.rs:2:20 ]
       │
     2 │     let [a, .., b, ..] = [1, 2, 3];
       │                    ─┬
       │                     ╰── second `..`
    ───╯
    "
    );
}

#[test]
fn slice_pattern_element_type_mismatch() {
    assert_error!(
        r#"
        fn main() {
            let a: [u8; 2] = [1, 2];
            let [x, true] = a;
            println!("{}", x);
        }
        "#,
        rustc: "mismatched types",
        @"
    Error: type mismatch: expected `u8`, provided `bool`
       ╭─[ main.rs:3:13 ]
       │
     3 │     let [x, true] = a;
       │             ──┬─
       │               ╰─── type mismatch
    ───╯
    "
    );
}

#[test]
fn slice_pattern_for_non_array() {
    assert_error!(
        r#"
        fn main() {
            let x: u32 = 5;
            let [a, ..] = x;
            println!("{}", a);
        }
        "#,
        rustc: "expected an array or slice, found `u32`",
        @"
    Error: type mismatch: expected `u32`, provided a slice pattern
       ╭─[ main.rs:3:9 ]
       │
     3 │     let [a, ..] = x;
       │         ───┬───
       │            ╰───── type mismatch
    ───╯
    "
    );
}

#[test]
fn slice_rest_bound_by_value() {
    assert_error!(
        r#"
        fn f(s: &[i32]) -> usize {
            match *s {
                [_, rest @ ..] => 1,
                [] => 0,
            }
        }
        fn main() {
            println!("{}", f(&[1, 2]));
        }
        "#,
        rustc: "the size for values of type `[i32]` cannot be known at compilation time",
        @"
    Error: cannot bind a value of type `[i32]` by value
       ╭─[ main.rs:3:13 ]
       │
     3 │         [_, rest @ ..] => 1,
       │             ────┬────
       │                 ╰────── the size is not known; consider using `ref`
    ───╯
    "
    );
}

#[test]
fn slice_pattern_for_array_of_generic_length() {
    assert_error!(
        r#"
        fn first<const N: usize>(a: [i32; N]) -> i32 {
            let [x, ..] = a;
            x
        }
        fn main() {
            println!("{}", first([1, 2]));
        }
        "#,
        rustc: fail,
        @"
    Error: cannot pattern-match on an array without a fixed length
       ╭─[ main.rs:2:9 ]
       │
     2 │     let [x, ..] = a;
       │         ───┬───
       │            ╰───── the matched value has type `[i32; N]`
    ───╯
    "
    );
}

// With no arm for the length at hand, nothing matches. This is only found when it happens:
// exhaustiveness is not checked ahead of time.
#[test]
fn no_slice_pattern_matches() {
    assert_error!(
        r#"
        fn f(s: &[i32]) -> i32 {
            match *s {
                [x] => x,
                [x, y] => x + y,
            }
        }
        fn main() {
            let a = [1, 2, 3];
            println!("{}", f(&a));
        }
        "#,
        rustc: "non-exhaustive patterns: `[]` and `[_, _, _, ..]` not covered",
        @"Error: no match arm matched the value"
    );
}

/// Whether the value is an array or a slice has to be known where the pattern is.
#[test]
fn slice_pattern_for_unknown_type() {
    assert_error!(
        r#"
        fn main() {
            let x = None;
            if let Some([a, b]) = x {
                let pair: (u8, u8) = (a, b);
            }
        }
        "#,
        rustc: "type annotations needed for `Option<_>`",
        @"
    Error: type annotations needed: the type must be known for a slice pattern
       ╭─[ main.rs:3:17 ]
       │
     3 │     if let Some([a, b]) = x {
       │                 ───┬──
       │                    ╰──── cannot infer type
       │
       ├─[ main.rs:3:17 ]
       │
     2 │     let x = None;
       │             ──┬─
       │               ╰─── the type of this expression is not known
    ───╯
    "
    );
}

/// A `let` pattern that names every element says that the value is an array of that
/// many elements.
#[test]
fn slice_pattern_in_let_infers_array() {
    assert_output(
        r#"
        trait Make {
            fn make() -> Self;
        }
        impl Make for [u8; 2] {
            fn make() -> Self {
                [1, 2]
            }
        }
        impl Make for [u16; 2] {
            fn make() -> Self {
                [5, 6]
            }
        }
        impl Make for [u8; 3] {
            fn make() -> Self {
                [7, 8, 9]
            }
        }

        fn main() {
            let [a, b] = Make::make();
            let first: u8 = a;
            println!("{} {}", first, b);
            let (c, [d, e]) = (3u8, Make::make());
            let pair: (u16, u16) = (d, e);
            println!("{} {} {}", c, pair.0, pair.1);
        }
        "#,
        "
        1 2
        3 5 6
        ",
    );
}

/// With `..` the pattern does not say how long the array is.
#[test]
fn slice_pattern_with_rest_in_let_for_unknown_type() {
    assert_error!(
        r#"
        trait Make {
            fn make() -> Self;
        }
        impl Make for [u8; 2] {
            fn make() -> Self {
                [1, 2]
            }
        }

        fn main() {
            let [a, ..] = Make::make();
            let first: u8 = a;
        }
        "#,
        rustc: [
            "type annotations needed",
            "cannot infer type",
        ],
        @"
    Error: type annotations needed: the type must be known for a slice pattern
        ╭─[ main.rs:11:9 ]
        │
     11 │     let [a, ..] = Make::make();
        │         ───┬───   ─────┬────
        │            ╰────────────────── cannot infer type
        │                        │
        │                        ╰────── generic parameter `Self` of function `make` is not known
    ────╯
    "
    );
}
