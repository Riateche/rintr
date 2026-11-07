//! `char`, byte, byte string and float literals: typing, storage, printing and pattern matching.
//!
//! `println_old!` renders values `Debug`-style, so a `char` prints with its quotes.
//!
//! Only the literals themselves are covered here. Arithmetic and comparison on the values
//! live in [`crate::floats`] and [`crate::operators`].

use crate::runner::assert_output;

#[test]
fn char_literal() {
    assert_output(
        r#"
        fn main() {
            let c = 'x';
            println_old!("{}", c);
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
            println_old!("{}", c);
        }
        "#,
        "'q'",
    );
}

#[test]
fn char_in_aggregates() {
    assert_output(
        r#"
        struct S { c: char, n: i32 }
        enum E { A(char), B }
        fn main() {
            let s = S { c: 'z', n: 4 };
            println_old!("{}", s.c);
            println_old!("{}", s.n);
            let t = ('a', 1);
            println_old!("{}", t.0);
            let e = E::A('q');
            match e {
                E::A(c) => println_old!("{}", c),
                E::B => println_old!("{}", 0),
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
            println_old!("{}", c);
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
            println_old!("{}", b);
        }
        fn main() {
            let b = b'a';
            println_old!("{}", b);
            f(b);
            println_old!("{}", b + 1_u8);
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
fn byte_string_literal() {
    assert_output(
        r#"
        fn sum(bytes: &[u8]) -> u32 {
            let mut total = 0;
            let mut i = 0;
            while i < bytes.len() {
                total += bytes[i] as u32;
                i += 1;
            }
            total
        }

        fn main() {
            let b: &[u8; 3] = b"abc";
            println_old!("{}", b.len());
            println_old!("{}", b[1]);
            println_old!("{}", sum(b));
            let empty = b"";
            println_old!("{}", empty.len());
        }
        "#,
        "
        3
        98
        294
        0
        ",
    );
}

#[test]
fn byte_string_escapes_and_continuation() {
    assert_output(
        r#"
        fn main() {
            let b = b"\x00\n\\\"\
                      z";
            println_old!("{}", b.len());
            println_old!("{}", b[0]);
            println_old!("{}", b[1]);
            println_old!("{}", b[2]);
            println_old!("{}", b[3]);
            println_old!("{}", b[4]);
            let raw = br"\n";
            println_old!("{}", raw.len());
        }
        "#,
        "
        5
        0
        10
        92
        34
        122
        2
        ",
    );
}

#[test]
fn byte_string_in_static() {
    assert_output(
        r#"
        static TABLE: &[u8; 4] = b"0123";

        fn digit(n: usize) -> u8 {
            TABLE[n]
        }

        fn main() {
            println_old!("{}", digit(2));
            println_old!("{}", TABLE as *const [u8; 4] == b"0123" as *const [u8; 4]);
        }
        "#,
        "
        50
        true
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
            println_old!("{}", a);
            println_old!("{}", b);
            println_old!("{}", inferred);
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
            println_old!("{}", a);
            println_old!("{}", b);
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
        struct S { f: f64, n: i32 }
        fn main() {
            let s = S { f: 1.25_f64, n: 2 };
            println_old!("{}", s.f);
            println_old!("{}", s.n);
            let t = (0.5_f32, 1_u8);
            println_old!("{}", t);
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
            println_old!("{}", t);
            println_old!("{}", f);
        }
        "#,
        "
        true
        false
        ",
    );
}
