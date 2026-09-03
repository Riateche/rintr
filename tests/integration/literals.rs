//! `char`, byte and float literals: typing, storage, printing and pattern matching.
//!
//! `println!` renders values `Debug`-style, so a `char` prints with its quotes.
//!
//! Arithmetic and comparison on `char` and on floats are not covered: `core`'s impls for
//! those types have no built-in override, so the interpreter executes their bodies, which
//! are defined in terms of the very operator being resolved and recurse without bound.
//! Only `f32`'s `Div` has an override today.

use crate::runner::assert_output;

#[test]
fn char_literal() {
    assert_output(
        r#"
        fn main() {
            let c = 'x';
            println!("{}", c);
        }
        "#,
        "'x'",
    );
}

#[test]
fn char_annotated() {
    assert_output(
        r#"
        fn main() {
            let c: char = 'q';
            println!("{}", c);
        }
        "#,
        "'q'",
    );
}

#[test]
fn char_in_aggregates() {
    assert_output(
        r#"
        struct S { c: char, n: u32 }
        enum E { A(char), B }
        fn main() {
            let s = S { c: 'z', n: 4_u32 };
            println!("{}", s.c);
            println!("{}", s.n);
            let t = ('a', 1_u32);
            println!("{}", t.0);
            let e = E::A('q');
            match e {
                E::A(c) => println!("{}", c),
                E::B => println!("{}", 0_u32),
            }
        }
        "#,
        "
        'z'
        4
        'a'
        'q'
        ",
    );
}

#[test]
fn char_escape_literals() {
    assert_output(
        r#"
        fn f(c: char) {
            println!("{}", c);
        }
        fn main() {
            f('\n');
            f('\'');
        }
        "#,
        r"
        '\n'
        '\''
        ",
    );
}

#[test]
fn byte_literal_is_u8() {
    assert_output(
        r#"
        fn f(b: u8) {
            println!("{}", b);
        }
        fn main() {
            let b = b'a';
            println!("{}", b);
            f(b);
            println!("{}", b + 1_u8);
        }
        "#,
        "
        97
        97
        98
        ",
    );
}

#[test]
fn float_literals() {
    assert_output(
        r#"
        fn main() {
            let a = 1.5_f32;
            let b = 2.25_f64;
            let inferred = 3.5;
            println!("{}", a);
            println!("{}", b);
            println!("{}", inferred);
        }
        "#,
        "
        1.5
        2.25
        3.5
        ",
    );
}

#[test]
fn float_annotated() {
    assert_output(
        r#"
        fn main() {
            let a: f32 = 1.5;
            let b: f64 = 2.25;
            println!("{}", a);
            println!("{}", b);
        }
        "#,
        "
        1.5
        2.25
        ",
    );
}

#[test]
fn float_in_aggregates() {
    assert_output(
        r#"
        struct S { f: f64, n: u32 }
        fn main() {
            let s = S { f: 1.25_f64, n: 2_u32 };
            println!("{}", s.f);
            println!("{}", s.n);
            let t = (0.5_f32, 1_u8);
            println!("{}", t);
        }
        "#,
        "
        1.25
        2
        (0.5, 1)
        ",
    );
}

#[test]
fn bool_literals() {
    assert_output(
        r#"
        fn main() {
            let t = true;
            let f: bool = false;
            println!("{}", t);
            println!("{}", f);
        }
        "#,
        "
        true
        false
        ",
    );
}
