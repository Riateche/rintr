//! Pattern matching: every pattern form the interpreter can execute, in `match`,
//! `let` and `let ... else` position.
//!
//! `Pattern::match_value` dispatches over eleven pattern kinds; these cover them, except
//! for slice patterns, which have their own file, `slice_patterns.rs`.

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
                }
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
        fn f(x: i32) {
            match x {
                1 => println!("{}", 10),
                2 => println!("{}", 20),
                _ => println!("{}", 30),
            }
        }
        fn main() {
            f(1);
            f(2);
            f(3);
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
                true => println!("{}", 1),
                false => println!("{}", 2),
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
                'a' => println!("{}", 1),
                'b' => println!("{}", 2),
                _ => println!("{}", 3),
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
        const A: i32 = 1;
        const B: i32 = 2;
        fn f(x: i32) {
            match x {
                A => println!("{}", 10),
                B => println!("{}", 20),
                _ => println!("{}", 30),
            }
        }
        fn main() {
            f(1);
            f(2);
            f(3);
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
fn range_pattern_forms() {
    assert_output(
        r#"
        fn inclusive(x: u32) -> u32 {
            match x {
                0..=2 => 1,
                3..=3 => 2,
                _ => 3,
            }
        }
        fn exclusive(x: u32) -> u32 {
            match x {
                0..2 => 1,
                2..4 => 2,
                _ => 3,
            }
        }
        fn from(x: u32) -> u32 {
            match x {
                3.. => 1,
                _ => 2,
            }
        }
        fn to(x: u32) -> u32 {
            match x {
                ..2 => 1,
                ..=3 => 2,
                _ => 3,
            }
        }
        fn main() {
            println!(
                "{} {} {} {} {}",
                inclusive(0),
                inclusive(2),
                inclusive(3),
                inclusive(4),
                inclusive(100)
            );
            println!(
                "{} {} {} {} {}",
                exclusive(0),
                exclusive(1),
                exclusive(2),
                exclusive(3),
                exclusive(4)
            );
            println!("{} {} {}", from(2), from(3), from(u32::MAX));
            println!("{} {} {} {} {}", to(0), to(1), to(2), to(3), to(4));
        }
        "#,
        "
        1 1 2 3 3
        1 1 2 2 3
        2 1 1
        1 1 2 2 3
        ",
    );
}

/// The order is the one of the type, not of its bytes: a negative number is below a
/// positive one, and a multi-byte value is not ordered by its lowest byte.
#[test]
fn range_pattern_order_is_by_value() {
    assert_output(
        r#"
        fn signed(x: i32) -> u32 {
            match x {
                -5..=-1 => 1,
                0 => 2,
                1..300 => 3,
                ..-5 => 4,
                _ => 5,
            }
        }
        fn float(x: f64) -> u32 {
            match x {
                -1.5..=0.5 => 1,
                _ => 2,
            }
        }
        fn main() {
            println!("{} {} {} {}", signed(-5), signed(-3), signed(-1), signed(0));
            println!(
                "{} {} {} {}",
                signed(1),
                signed(256),
                signed(299),
                signed(300)
            );
            println!("{} {}", signed(-6), signed(i32::MIN));
            println!(
                "{} {} {} {}",
                float(-1.5),
                float(0.0),
                float(0.75),
                float(-2.0)
            );
        }
        "#,
        "
        1 1 1 2
        3 3 3 5
        4 4
        1 1 2 2
        ",
    );
}

#[test]
fn range_pattern_char_and_byte() {
    assert_output(
        r#"
        fn kind(c: char) -> u32 {
            match c {
                'a'..='z' => 1,
                'A'..='Z' => 2,
                '0'..='9' => 3,
                '\u{80}'.. => 4,
                _ => 5,
            }
        }
        fn is_digit(b: u8) -> bool {
            match b {
                b'0'..=b'9' => true,
                _ => false,
            }
        }
        fn main() {
            println!(
                "{} {} {} {} {}",
                kind('q'),
                kind('Q'),
                kind('7'),
                kind('é'),
                kind(' ')
            );
            println!("{} {}", is_digit(b'5'), is_digit(b'x'));
        }
        "#,
        "
        1 2 3 4 5
        true false
        ",
    );
}

#[test]
fn range_pattern_const_bounds() {
    assert_output(
        r#"
        const MAX_ONE_B: u32 = 0x80;
        const MAX_TWO_B: u32 = 0x800;
        mod limits {
            pub const LOW: u8 = 10;
        }
        fn len(code: u32) -> usize {
            match code {
                ..MAX_ONE_B => 1,
                ..MAX_TWO_B => 2,
                _ => 3,
            }
        }
        fn band(x: u8) -> u32 {
            match x {
                u8::MIN..limits::LOW => 1,
                limits::LOW..=200 => 2,
                201..=u8::MAX => 3,
            }
        }
        fn main() {
            println!("{} {} {} {}", len(0x7f), len(0x80), len(0x7ff), len(0x800));
            println!(
                "{} {} {} {} {}",
                band(0),
                band(9),
                band(10),
                band(200),
                band(255)
            );
        }
        "#,
        "
        1 2 2 3
        1 1 2 2 3
        ",
    );
}

#[test]
fn range_pattern_inside_other_patterns() {
    assert_output(
        r#"
        fn f(x: Option<(u32, i8)>) -> u32 {
            match x {
                Some((n @ 1..=5, -1..=1)) => n,
                Some((10..20 | 30..40, _)) => 100,
                Some(_) => 200,
                None => 300,
            }
        }
        fn main() {
            println!(
                "{} {} {}",
                f(Some((3, 0))),
                f(Some((3, 2))),
                f(Some((6, 0)))
            );
            println!(
                "{} {} {}",
                f(Some((15, 9))),
                f(Some((35, 9))),
                f(Some((25, 9)))
            );
            println!("{}", f(None));
            let value = 7_u32;
            let reference = &value;
            if let &(5..=9) = reference {
                println!("in range");
            }
            match reference {
                &(8..) => println!("high"),
                &(..8) => println!("low"),
            }
        }
        "#,
        "
        3 200 200
        100 100 200
        300
        in range
        low
        ",
    );
}

#[test]
fn range_pattern_type_mismatch() {
    assert_error!(
        r#"
        const A: u32 = 1;
        fn main() {
            let x = 1_u64;
            match x {
                A..=5 => println!("{}", 10),
                _ => println!("{}", 20),
            }
        }
        "#,
        rustc: "mismatched types",
        @r#"
    Error: type mismatch: expected `u64`, provided `u32`
       ╭─[ main.rs:5:9 ]
       │
     5 │         A..=5 => println!("{}", 10),
       │         ┬
       │         ╰── type mismatch
    ───╯
    "#
    );
}

#[test]
fn range_pattern_bound_must_be_a_constant() {
    assert_error!(
        r#"
        fn limit() -> u32 {
            5
        }
        fn main() {
            match 1_u32 {
                0..limit => println!("{}", 10),
                _ => println!("{}", 20),
            }
        }
        "#,
        rustc: "only `char` and numeric types are allowed in range patterns",
        @r#"
    Error: expected a literal or a constant as a range pattern bound
       ╭─[ main.rs:6:12 ]
       │
     6 │         0..limit => println!("{}", 10),
       │            ──┬──
       │              ╰──── not a valid range bound
    ───╯
    "#
    );
}

/// A bound with a minus sign is a negative literal, which an unsigned type has none of.
/// That is also reported when the type is only settled after the pattern.
#[test]
fn range_pattern_negative_bound_of_unsigned_type() {
    assert_error!(
        r#"
        fn main() {
            match 1_u32 {
                -1..=5 => println!("{}", 10),
                _ => println!("{}", 20),
            }
        }
        "#,
        rustc: "the trait bound `u32: Neg` is not satisfied",
        @r#"
    Error: cannot apply unary operator `-` to type `u32`
       ╭─[ main.rs:3:9 ]
       │
     3 │         -1..=5 => println!("{}", 10),
       │         ─┬
       │          ╰── this type has no negative values
    ───╯
    "#
    );
    assert_error!(
        r#"
        fn main() {
            let x = 1;
            match x {
                ..-1 => println!("{}", 10),
                _ => println!("{}", 20),
            }
            let y: u8 = x;
        }
        "#,
        rustc: "the trait bound `u8: Neg` is not satisfied",
        @r#"
    Error: cannot apply unary operator `-` to type `u8`
       ╭─[ main.rs:4:11 ]
       │
     4 │         ..-1 => println!("{}", 10),
       │           ─┬
       │            ╰── this type has no negative values
    ───╯
    "#
    );
}

#[test]
fn range_pattern_needs_an_ordered_type() {
    assert_error!(
        r#"
        fn main() {
            match true {
                false..=true => println!("{}", 10),
            }
        }
        "#,
        rustc: "only `char` and numeric types are allowed in range patterns",
        @r#"
    Error: type mismatch: expected `bool`, provided a range pattern
       ╭─[ main.rs:3:9 ]
       │
     3 │         false..=true => println!("{}", 10),
       │         ──────┬─────
       │               ╰─────── type mismatch
    ───╯
    "#
    );
}

#[test]
fn or_pattern_literals() {
    assert_output(
        r#"
        fn f(x: i32) {
            match x {
                1 | 2 => println!("{}", 10),
                _ => println!("{}", 20),
            }
        }
        fn main() {
            f(1);
            f(2);
            f(3);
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
        enum E {
            A,
            B,
            C,
        }
        fn f(e: E) {
            match e {
                E::A | E::B => println!("{}", 1),
                E::C => println!("{}", 2),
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
        fn f(x: i32) {
            match x {
                n @ 2 => println!("{}", n),
                _ => println!("{}", 0),
            }
        }
        fn main() {
            f(2);
            f(3);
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
            let (x) = 1;
            println!("{}", x);
            match x {
                (1) => println!("{}", 10),
                _ => println!("{}", 20),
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
            let x = 3;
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
        fn f(x: i32) {
            match x {
                n if n > 3 => println!("{}", 1),
                _ => println!("{}", 2),
            }
        }
        fn main() {
            f(5);
            f(1);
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
        fn f(x: i32) {
            match x {
                n if n > 3 => println!("{}", 1),
                n if n > 0 => println!("{}", 2),
                _ => println!("{}", 3),
            }
        }
        fn main() {
            f(5);
            f(1);
            f(0);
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
        enum E {
            A(i32),
            B,
        }
        fn f(e: E) {
            match e {
                E::A(v) if v > 10 => println!("{}", v),
                E::A(v) => println!("{}", 0),
                E::B => println!("{}", 1),
            }
        }
        fn main() {
            f(E::A(20));
            f(E::A(5));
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
        struct P {
            x: u8,
            y: u32,
            z: u64,
        }
        fn main() {
            let p = P {
                x: 1_u8,
                y: 2_u32,
                z: 3_u64,
            };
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
        struct P {
            x: u8,
            y: u32,
            z: u64,
        }
        fn main() {
            let p = P {
                x: 1_u8,
                y: 2_u32,
                z: 3_u64,
            };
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
        enum E {
            V(u8, u32, u64),
            W,
        }
        fn f(e: E) {
            match e {
                E::V(a, b, c) => {
                    println!("{}", a);
                    println!("{}", b);
                    println!("{}", c);
                }
                E::W => println!("{}", 0),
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
        enum E {
            V { a: u8, b: u32 },
            W,
        }
        fn f(e: E) {
            match e {
                E::V { a, b } => {
                    println!("{}", a);
                    println!("{}", b);
                }
                E::W => println!("{}", 0),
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
/// The type parameters of a generic type are for the matched value to say, also when the
/// pattern names its fields.
#[test]
fn struct_pattern_of_generic_type() {
    assert_output(
        r#"
        struct Pair<A, B> {
            first: A,
            second: B,
        }
        enum E<T> {
            Value { value: T },
            Count { count: u32 },
        }
        fn count<T>(e: &E<T>) -> u32 {
            match e {
                E::Value { .. } => 0,
                E::Count { count } => *count,
            }
        }
        fn main() {
            let Pair { first, second } = Pair {
                first: 1_u8,
                second: true,
            };
            println!("{} {}", first, second);
            println!("{}", count(&E::<()>::Count { count: 2 }));
            println!("{}", count(&E::Value { value: 'x' }));
            if let E::Value { value } = (E::Value { value: 7_i64 }) {
                println!("{}", value);
            }
        }
        "#,
        "
        1 true
        2
        0
        7
        ",
    );
}

#[test]
fn single_variant_enum_pattern() {
    assert_output(
        r#"
        enum Tuple {
            V(u8, u32),
        }
        enum Struct {
            V { a: u8, b: u32 },
        }
        enum Unit {
            V,
        }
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
                Unit::V => println!("{}", 5),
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
                (1_u8, 3_u32) => println!("{}", 10),
                (1_u8, 2_u32) => println!("{}", 20),
                (2_u8, 2_u32) => println!("{}", 30),
                _ => println!("{}", 40),
            }
        }
        fn main() {
            f(3);
            f(2);
            f(9);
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
        enum E {
            A(i32),
            B,
        }
        struct S {
            e: E,
            n: i32,
        }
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
            f(S { e: E::A(5), n: 9 });
            f(S { e: E::B, n: 7 });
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
        struct S {
            a: i32,
            b: i32,
        }
        fn main() {
            let s = S { a: 1, b: 2 };
            let S { a, a } = s;
            println!("{}", a);
        }
        "#,
        rustc: fail,
        @"
    Error: field `a` bound multiple times in the pattern
       ╭─[ main.rs:7:16 ]
       │
     7 │     let S { a, a } = s;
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
        enum E {
            A(i32),
        }
        fn main() {
            let e = E::A(1);
            match e {
                E::A => println!("{}", 1),
            }
        }
        "#,
        rustc: "expected unit struct, unit variant or constant, found tuple variant `E::A`",
        @r#"
    Error: expected unit struct, unit variant or constant, found enum variant `A`
       ╭─[ main.rs:7:9 ]
       │
     7 │         E::A => println!("{}", 1),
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
            let x = 1;
            match x {
                1 | true => println!("{}", 10),
                _ => println!("{}", 20),
            }
        }
        "#,
        rustc: [
            "mismatched types",
            "expected integer, found `bool`",
        ],
        @r#"
    Error: type mismatch: expected `{integer}`, provided `bool`
       ╭─[ main.rs:4:13 ]
       │
     4 │         1 | true => println!("{}", 10),
       │             ──┬─
       │               ╰─── type mismatch
    ───╯
    "#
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
                A => println!("{}", 10),
                _ => println!("{}", 20),
            }
        }
        "#,
        rustc: "mismatched types",
        @r#"
    Error: type mismatch: expected `u64`, provided `u32`
       ╭─[ main.rs:5:9 ]
       │
     5 │         A => println!("{}", 10),
       │         ┬
       │         ╰── type mismatch
    ───╯
    "#
    );
}

#[test]
fn if_let() {
    assert_output(
        r#"
        enum E {
            A(u32),
            B,
        }

        fn show(value: E) -> u32 {
            if let E::A(inner) = value { inner } else { 100 }
        }

        fn main() {
            println!("{}", show(E::A(7)));
            println!("{}", show(E::B));
            if let E::A(inner) = E::A(3) {
                println!("{}", inner);
            }
            // No `else`: the expression is `()` whether or not the pattern matched.
            if let E::A(inner) = E::B {
                println!("{}", inner);
            }
            println!("{}", 0);
        }
        "#,
        "
        7
        100
        3
        0
        ",
    );
}

/// The branches of an `if let` may hold `if let`s of their own.
#[test]
fn nested_if_let() {
    assert_output(
        r#"
        fn show(outer: Option<u32>, inner: Option<u32>) -> u32 {
            if let Some(a) = outer {
                if let Some(b) = inner { a + b } else { a }
            } else {
                0
            }
        }

        fn main() {
            println!("{}", show(Some(1), Some(2)));
            println!("{}", show(Some(1), None));
            println!("{}", show(None, Some(2)));
        }
        "#,
        "
        3
        1
        0
        ",
    );
}

/// A `let` in a condition may be chained with plain conditions and other `let`s by `&&`.
/// The `else` branch runs whichever subcondition fails.
#[test]
fn let_chain() {
    assert_output(
        r#"
        fn show(a: Option<u32>, b: Option<u32>) -> u32 {
            if let Some(x) = a
                && x > 1
                && let Some(y) = b
            {
                x + y
            } else {
                100
            }
        }

        fn main() {
            println!("{}", show(Some(2), Some(3)));
            println!("{}", show(None, Some(3)));
            println!("{}", show(Some(1), Some(3)));
            println!("{}", show(Some(2), None));
        }
        "#,
        "
        5
        100
        100
        100
        ",
    );
}

/// Without an `else`, a chain that fails does nothing. A chain may start with a plain
/// condition, which is evaluated before the `let` after it.
#[test]
fn let_chain_without_else() {
    assert_output(
        r#"
        fn main() {
            let flag = true;
            let a = Some(4u32);
            if flag && let Some(x) = a {
                println!("{}", x);
            }
            if !flag && let Some(x) = a {
                println!("{}", x + 10);
            }
            if let Some(x) = a
                && x > 10
            {
                println!("{}", x + 20);
            }
            println!("{}", 0);
        }
        "#,
        "
        4
        0
        ",
    );
}

/// A binding is in scope for the subconditions after it -- where it can be shadowed -- but not for
/// its own scrutinee, which still sees the outer variable.
#[test]
fn let_chain_binding_is_visible_to_later_subconditions() {
    assert_output(
        r#"
        fn half(n: u32) -> Option<u32> {
            if n % 2 == 0 { Some(n / 2) } else { None }
        }

        fn show(n: Option<u32>) -> u32 {
            if let Some(n) = n
                && let Some(n) = half(n)
                && let Some(n) = half(n)
            {
                n
            } else {
                100
            }
        }

        fn main() {
            println!("{}", show(Some(12)));
            println!("{}", show(Some(6)));
            println!("{}", show(Some(5)));
            println!("{}", show(None));
        }
        "#,
        "
        3
        100
        100
        100
        ",
    );
}

/// The `else` of a chain may be another `if` with a chain of its own.
#[test]
fn let_chain_in_else_if() {
    assert_output(
        r#"
        fn show(a: Option<u32>, b: Option<u32>) -> u32 {
            if let Some(x) = a
                && x > 5
            {
                1
            } else if let Some(y) = b
                && y > 5
            {
                2
            } else {
                3
            }
        }

        fn main() {
            println!("{}", show(Some(6), Some(6)));
            println!("{}", show(Some(1), Some(6)));
            println!("{}", show(Some(1), None));
        }
        "#,
        "
        1
        2
        3
        ",
    );
}

/// A `break` or `continue` in the body of a chain targets the enclosing loop.
#[test]
fn let_chain_body_jumps_to_enclosing_loop() {
    assert_output(
        r#"
        fn main() {
            let mut i = 0u32;
            loop {
                i += 1;
                let v = if i < 5 { Some(i) } else { None };
                if let Some(x) = v
                    && x % 2 == 0
                {
                    continue;
                }
                if i > 4
                    && let None = v
                {
                    break;
                }
                println!("{}", i);
            }
        }
        "#,
        "
        1
        3
        ",
    );
}

/// A `let` is only part of a chain as an operand of the condition's outermost `&&`s.
#[test]
fn let_in_parentheses() {
    assert_error!(
        r#"
        fn main() {
            let a = Some(1u32);
            if (let Some(x) = a) && x > 0 {
                println!("{}", x);
            }
        }
        "#,
        rustc: fail,
        @"
    Error: expected expression, found `let` statement
       ╭─[ main.rs:3:9 ]
       │
     3 │     if (let Some(x) = a) && x > 0 {
       │         ───────┬───────
       │                ╰───────── only supported directly in conditions of `if` and `while` expressions
    ───╯
    "
    );
}

/// `||` does not chain `let`s.
#[test]
fn let_under_or() {
    assert_error!(
        r#"
        fn main() {
            let a = Some(1u32);
            if true || let Some(x) = a {
                println!("{}", 1);
            }
        }
        "#,
        rustc: "`||` operators are not supported in let chain conditions",
        @"
    Error: expected expression, found `let` statement
       ╭─[ main.rs:3:16 ]
       │
     3 │     if true || let Some(x) = a {
       │                ───────┬───────
       │                       ╰───────── only supported directly in conditions of `if` and `while` expressions
    ───╯
    "
    );
}

/// A `let` is not an expression outside a condition.
#[test]
fn let_as_a_value() {
    assert_error!(
        r#"
        fn main() {
            let a = Some(1u32);
            let b = let Some(x) = a;
        }
        "#,
        rustc: fail,
        @"
    Error: expected expression, found `let` statement
       ╭─[ main.rs:3:13 ]
       │
     3 │     let b = let Some(x) = a;
       │             ───────┬───────
       │                    ╰───────── only supported directly in conditions of `if` and `while` expressions
    ───╯
    "
    );
}

/// A guard may be a let chain in Rust, which is not implemented.
#[test]
fn let_in_match_guard() {
    assert_error!(
        r#"
        fn main() {
            let a = Some(1u32);
            let b = Some(2u32);
            match a {
                Some(x)
                    if let Some(y) = b
                        && x < y =>
                {
                    println!("{}", x + y)
                }
                _ => println!("{}", 0),
            }
        }
        "#,
        rustc: ok,
        @"
    Error: unsupported `let` in a match guard
       ╭─[ main.rs:6:16 ]
       │
     6 │ ╭─▶             if let Some(y) = b
     7 │ ├─▶                 && x < y =>
       │ │
       │ ╰───────────────────────────────── unsupported
    ───╯
    "
    );
}

/// A guard sees the pattern's bindings, so it belongs to the arm's scope -- and a block in
/// one therefore nests inside that scope rather than the enclosing one.
#[test]
fn match_guard_containing_block() {
    assert_output(
        r#"
        fn main() {
            let x = 5;
            let r = match x {
                n if {
                    let doubled = n * 2;
                    doubled > 8
                } =>
                {
                    n
                }
                _ => 0,
            };
            println!("{}", r);

            let y = 1;
            let s = match y {
                n if {
                    let doubled = n * 2;
                    doubled > 8
                } =>
                {
                    n
                }
                _ => 0,
            };
            println!("{}", s);
        }
        "#,
        "
        5
        0
        ",
    );
}

/// A `ref` binding borrows the matched value in place: it has reference type, and the value
/// is neither moved nor copied out.
#[test]
fn ref_binding() {
    assert_output(
        r#"
        struct D {
            x: u32,
        }
        enum E {
            A,
            B(D),
        }
        fn take(d: &D) -> u32 {
            d.x
        }
        fn main() {
            let e = E::B(D { x: 7 });
            let r = match e {
                E::A => 0,
                E::B(ref d) => take(d),
            };
            println!("{}", r);
            // `e` was borrowed rather than moved, so it is still whole.
            if let E::B(ref d) = e {
                println!("{}", d.x);
            }
            let ref y = e;
            if let E::B(ref d) = *y {
                println!("{}", take(d));
            }
        }
        "#,
        "
        7
        7
        7
        ",
    );
}

/// A `ref mut` binding writes through to the matched value.
#[test]
fn ref_mut_binding() {
    assert_output(
        r#"
        struct D {
            x: u32,
        }
        fn main() {
            let mut o = Some(D { x: 1 });
            if let Some(ref mut d) = o {
                d.x += 10;
            }
            match o {
                Some(D { ref mut x }) => *x *= 2,
                None => {}
            }
            let Some(d) = o else { return };
            println!("{}", d.x);
        }
        "#,
        "
        22
        ",
    );
}

/// `ref` in an argument pattern, a closure argument and in front of an `@` subpattern.
#[test]
fn ref_binding_in_arguments_and_subpatterns() {
    assert_output(
        r#"
        struct D {
            x: u32,
        }
        fn get(ref d: D) -> u32 {
            let r: &D = d;
            r.x
        }
        fn main() {
            println!("{}", get(D { x: 1 }));
            let f = |ref d: D| -> u32 {
                let r: &D = d;
                r.x
            };
            println!("{}", f(D { x: 2 }));
            let o = Some(D { x: 3 });
            if let ref whole @ Some(_) = o {
                if let Some(ref d) = *whole {
                    println!("{}", d.x);
                }
            }
            let zst = ((), 4u32);
            let (ref unit, n) = zst;
            let _: &() = unit;
            println!("{}", n);
        }
        "#,
        "
        1
        2
        3
        4
        ",
    );
}

/// The value a `ref` binding borrows is dropped once, by its owner, after the borrow.
#[test]
fn ref_binding_does_not_move_out() {
    assert_output(
        r#"
        struct S(u32);
        impl Drop for S {
            fn drop(&mut self) {
                println!("{}", self.0);
            }
        }
        fn main() {
            let o = Some(S(1));
            match o {
                Some(ref s) => println!("{}", s.0 + 10),
                None => {}
            }
            println!("{}", 2);
        }
        "#,
        "
        11
        2
        1
        ",
    );
}
