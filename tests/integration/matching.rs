//! Pattern matching: every pattern form the interpreter can execute, in `match`,
//! `let` and `let ... else` position.
//!
//! `Pattern::match_value` dispatches over eleven pattern kinds; these cover the ones
//! that run. Range and slice patterns bail as unsupported and are not tested here.

use crate::{assert_error, runner::assert_output};

#[test]
fn matching_on_enum() {
    assert_output(
        r#"
        enum E {
            A,
            B(u32),
            C { f: u32 },
        }
        fn f(value: E) {
            match value {
                E::A => println!("{}", 1),
                E::B(v) => {
                    println!("{}", 2);
                    println!("{}", v);
                },
                E::C { f } => {
                    println!("{}", 3);
                    println!("{}", f);
                }
            }

        }

        fn main() {
            f(E::A);
            f(E::B(20));
            f(E::C { f: 30 });
        }
        "#,
        "
        1
        2
        20
        3
        30
        ",
    );
}

#[test]
fn let_else_on_enum() {
    assert_output(
        r#"
        enum E {
            A,
            B(u32),
            C { f: u32 },
        }
        fn f(value: E) {
            let E::B(v) = value else {
                println!("{}", 10);
                return;
            };
            println!("{}", v);
        }
        fn g(value: E) {
            let E::C { f } = value else {
                println!("{}", 20);
                return;
            };
            println!("{}", f);
        }

        fn main() {
            f(E::A);
            f(E::B(1));
            g(E::A);
            g(E::C { f: 2 });
        }
        "#,
        "
        10
        1
        20
        2
        ",
    );
}

#[test]
fn literal_pattern() {
    assert_output(
        r#"
        fn f(x: u32) {
            match x {
                1_u32 => println!("{}", 10_u32),
                2_u32 => println!("{}", 20_u32),
                _ => println!("{}", 30_u32),
            }
        }
        fn main() {
            f(1_u32);
            f(2_u32);
            f(3_u32);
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
fn bool_pattern() {
    assert_output(
        r#"
        fn f(b: bool) {
            match b {
                true => println!("{}", 1_u32),
                false => println!("{}", 2_u32),
            }
        }
        fn main() {
            f(true);
            f(false);
        }
        "#,
        "
        1
        2
        ",
    );
}

#[test]
fn char_pattern() {
    assert_output(
        r#"
        fn f(c: char) {
            match c {
                'a' => println!("{}", 1_u32),
                'b' => println!("{}", 2_u32),
                _ => println!("{}", 3_u32),
            }
        }
        fn main() {
            f('a');
            f('b');
            f('z');
        }
        "#,
        "
        1
        2
        3
        ",
    );
}

#[test]
fn const_pattern() {
    assert_output(
        r#"
        const A: u32 = 1;
        const B: u32 = 2;
        fn f(x: u32) {
            match x {
                A => println!("{}", 10_u32),
                B => println!("{}", 20_u32),
                _ => println!("{}", 30_u32),
            }
        }
        fn main() {
            f(1_u32);
            f(2_u32);
            f(3_u32);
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
fn or_pattern_literals() {
    assert_output(
        r#"
        fn f(x: u32) {
            match x {
                1_u32 | 2_u32 => println!("{}", 10_u32),
                _ => println!("{}", 20_u32),
            }
        }
        fn main() {
            f(1_u32);
            f(2_u32);
            f(3_u32);
        }
        "#,
        "
        10
        10
        20
        ",
    );
}

#[test]
fn or_pattern_variants() {
    assert_output(
        r#"
        enum E { A, B, C }
        fn f(e: E) {
            match e {
                E::A | E::B => println!("{}", 1_u32),
                E::C => println!("{}", 2_u32),
            }
        }
        fn main() {
            f(E::A);
            f(E::B);
            f(E::C);
        }
        "#,
        "
        1
        1
        2
        ",
    );
}

#[test]
fn binding_with_subpattern() {
    assert_output(
        r#"
        fn f(x: u32) {
            match x {
                n @ 2_u32 => println!("{}", n),
                _ => println!("{}", 0_u32),
            }
        }
        fn main() {
            f(2_u32);
            f(3_u32);
        }
        "#,
        "
        2
        0
        ",
    );
}

#[test]
fn parenthesized_pattern() {
    assert_output(
        r#"
        fn main() {
            let (x) = 1_u32;
            println!("{}", x);
            match x {
                (1_u32) => println!("{}", 10_u32),
                _ => println!("{}", 20_u32),
            }
        }
        "#,
        "
        1
        10
        ",
    );
}

#[test]
fn wildcard_pattern() {
    assert_output(
        r#"
        fn main() {
            let x = 3_u32;
            match x {
                _ => println!("{}", x),
            }
        }
        "#,
        "3",
    );
}

#[test]
fn match_guard() {
    assert_output(
        r#"
        fn f(x: u32) {
            match x {
                n if n > 3_u32 => println!("{}", 1_u32),
                _ => println!("{}", 2_u32),
            }
        }
        fn main() {
            f(5_u32);
            f(1_u32);
        }
        "#,
        "
        1
        2
        ",
    );
}

#[test]
fn match_guard_falls_through_to_later_arm() {
    assert_output(
        r#"
        fn f(x: u32) {
            match x {
                n if n > 3_u32 => println!("{}", 1_u32),
                n if n > 0_u32 => println!("{}", 2_u32),
                _ => println!("{}", 3_u32),
            }
        }
        fn main() {
            f(5_u32);
            f(1_u32);
            f(0_u32);
        }
        "#,
        "
        1
        2
        3
        ",
    );
}

#[test]
fn match_guard_reads_binding_from_pattern() {
    assert_output(
        r#"
        enum E { A(u32), B }
        fn f(e: E) {
            match e {
                E::A(v) if v > 10_u32 => println!("{}", v),
                E::A(v) => println!("{}", 0_u32),
                E::B => println!("{}", 1_u32),
            }
        }
        fn main() {
            f(E::A(20_u32));
            f(E::A(5_u32));
            f(E::B);
        }
        "#,
        "
        20
        0
        1
        ",
    );
}

// The field offsets of every field but the first are computed by walking the preceding
// fields' sizes, so a pattern must bind a field past the first for that loop to run.
#[test]
fn struct_pattern_binds_field_at_nonzero_offset() {
    assert_output(
        r#"
        struct P { x: u8, y: u32, z: u64 }
        fn main() {
            let p = P { x: 1_u8, y: 2_u32, z: 3_u64 };
            let P { x, y, z } = p;
            println!("{}", x);
            println!("{}", y);
            println!("{}", z);
        }
        "#,
        "
        1
        2
        3
        ",
    );
}

#[test]
fn struct_pattern_with_rest() {
    assert_output(
        r#"
        struct P { x: u8, y: u32, z: u64 }
        fn main() {
            let p = P { x: 1_u8, y: 2_u32, z: 3_u64 };
            let P { z, .. } = p;
            println!("{}", z);
        }
        "#,
        "3",
    );
}

#[test]
fn tuple_struct_pattern_binds_field_at_nonzero_offset() {
    assert_output(
        r#"
        struct S(u8, u32, u64);
        fn main() {
            let s = S(1_u8, 2_u32, 3_u64);
            let S(a, b, c) = s;
            println!("{}", a);
            println!("{}", b);
            println!("{}", c);
        }
        "#,
        "
        1
        2
        3
        ",
    );
}

#[test]
fn tuple_variant_pattern_binds_field_at_nonzero_offset() {
    assert_output(
        r#"
        enum E { V(u8, u32, u64), W }
        fn f(e: E) {
            match e {
                E::V(a, b, c) => {
                    println!("{}", a);
                    println!("{}", b);
                    println!("{}", c);
                }
                E::W => println!("{}", 0_u32),
            }
        }
        fn main() {
            f(E::V(1_u8, 2_u32, 3_u64));
            f(E::W);
        }
        "#,
        "
        1
        2
        3
        0
        ",
    );
}

#[test]
fn struct_variant_pattern_binds_field_at_nonzero_offset() {
    assert_output(
        r#"
        enum E { V { a: u8, b: u32 }, W }
        fn f(e: E) {
            match e {
                E::V { a, b } => {
                    println!("{}", a);
                    println!("{}", b);
                }
                E::W => println!("{}", 0_u32),
            }
        }
        fn main() {
            f(E::V { a: 1_u8, b: 2_u32 });
            f(E::W);
        }
        "#,
        "
        1
        2
        0
        ",
    );
}

// A single-variant enum with no `#[repr]` stores no discriminant bytes, so its patterns
// take a different layout path than a multi-variant enum's.
#[test]
fn single_variant_enum_pattern() {
    assert_output(
        r#"
        enum Tuple { V(u8, u32) }
        enum Struct { V { a: u8, b: u32 } }
        enum Unit { V }
        fn main() {
            let t = Tuple::V(1_u8, 2_u32);
            match t {
                Tuple::V(a, b) => {
                    println!("{}", a);
                    println!("{}", b);
                }
            }
            let s = Struct::V { a: 3_u8, b: 4_u32 };
            let Struct::V { a, b } = s;
            println!("{}", a);
            println!("{}", b);
            let u = Unit::V;
            match u {
                Unit::V => println!("{}", 5_u32),
            }
        }
        "#,
        "
        1
        2
        3
        4
        5
        ",
    );
}

#[test]
fn tuple_pattern_binds_field_at_nonzero_offset() {
    assert_output(
        r#"
        fn main() {
            let (a, b, c) = (1_u8, 2_u32, 3_u64);
            println!("{}", a);
            println!("{}", b);
            println!("{}", c);
        }
        "#,
        "
        1
        2
        3
        ",
    );
}

// The second element is the one that differs, so the tuple pattern must actually compare
// each field at its own offset rather than stopping after the first.
#[test]
fn refutable_tuple_pattern_compares_every_field() {
    assert_output(
        r#"
        fn f(t: u32) {
            let pair = (1_u8, t);
            match pair {
                (1_u8, 3_u32) => println!("{}", 10_u32),
                (1_u8, 2_u32) => println!("{}", 20_u32),
                (2_u8, 2_u32) => println!("{}", 30_u32),
                _ => println!("{}", 40_u32),
            }
        }
        fn main() {
            f(3_u32);
            f(2_u32);
            f(9_u32);
        }
        "#,
        "
        10
        20
        40
        ",
    );
}

#[test]
fn nested_pattern() {
    assert_output(
        r#"
        enum E { A(u32), B }
        struct S { e: E, n: u32 }
        fn f(s: S) {
            match s {
                S { e: E::A(v), n } => {
                    println!("{}", v);
                    println!("{}", n);
                }
                S { e: E::B, n } => println!("{}", n),
            }
        }
        fn main() {
            f(S { e: E::A(5_u32), n: 9_u32 });
            f(S { e: E::B, n: 7_u32 });
        }
        "#,
        "
        5
        9
        7
        ",
    );
}

#[test]
fn field_bound_twice_in_pattern() {
    assert_error!(
        r#"
        struct S { a: u32, b: u32 }
        fn main() {
            let s = S { a: 1_u32, b: 2_u32 };
            let S { a, a } = s;
            println!("{}", a);
        }
        "#,
        @"
    Error: field `a` bound multiple times in the pattern
       ╭─[ main.rs:4:16 ]
       │
     4 │     let S { a, a } = s;
       │                ┬
       │                ╰── multiple uses of the same field
    ───╯
    "
    );
}

#[test]
fn tuple_variant_used_as_unit_pattern() {
    assert_error!(
        r#"
        enum E { A(u32) }
        fn main() {
            let e = E::A(1_u32);
            match e {
                E::A => println!("{}", 1_u32),
            }
        }
        "#,
        @r#"
    Error: expected unit struct, unit variant or constant, found enum variant `A`
       ╭─[ main.rs:5:9 ]
       │
     5 │         E::A => println!("{}", 1_u32),
       │         ──┬─
       │           ╰─── not a valid pattern
    ───╯
    "#
    );
}

#[test]
fn or_pattern_alternatives_must_have_one_type() {
    assert_error!(
        r#"
        fn main() {
            let x = 1_u32;
            match x {
                1_u32 | true => println!("{}", 10_u32),
                _ => println!("{}", 20_u32),
            }
        }
        "#,
        @"
    Error: type mismatch: expected `bool`, provided `u32`
       ╭─[ main.rs:2:13 ]
       │
     2 │     let x = 1_u32;
       │             ──┬──
       │               ╰──── type mismatch
    ───╯
    "
    );
}

#[test]
fn const_pattern_type_mismatch() {
    assert_error!(
        r#"
        const A: u32 = 1;
        fn main() {
            let x = 1_u64;
            match x {
                A => println!("{}", 10_u32),
                _ => println!("{}", 20_u32),
            }
        }
        "#,
        @"
    Error: type mismatch: expected `u32`, provided `u64`
       ╭─[ main.rs:3:13 ]
       │
     3 │     let x = 1_u64;
       │             ──┬──
       │               ╰──── type mismatch
    ───╯
    "
    );
}
