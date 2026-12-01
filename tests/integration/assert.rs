//! `assert!` and `assert_eq!`. Both are expanded as `rustc` expands them, so a failure is
//! a panic raised by `core`, with the message `core` gives it.

use crate::{
    assert_error,
    runner::{assert_output, execute},
};

#[test]
fn assert_success() {
    assert_output(
        r#"
        fn main() {
            assert!(true);
            println!("{}", 1);
        }
        "#,
        "1",
    );

    assert_output(
        r#"
        fn main() {
            let a = true;
            assert!(a);
            println!("{}", 1);
        }
        "#,
        "1",
    );
}

#[test]
#[should_panic(expected = "assertion failed")]
fn assert_fails() {
    execute(
        r#"
        fn main() {
            assert!(false);
        }
        "#,
    );
}

#[test]
fn assert_failure_names_the_condition() {
    assert_error!(
        r#"
        fn main() {
            let x = 2_u32;
            assert!(x > 5 || x == 3);
        }
        "#,
        rustc: { compile: ok, run: fail },
        @"
    Error: panicked: assertion failed: x > 5 || x == 3
       ╭─[ main.rs:3:5 ]
       │
     3 │     assert!(x > 5 || x == 3);
       │     ───┬──
       │        ╰──── panicked here
    ───╯
    "
    );
}

#[test]
fn assert_with_message() {
    assert_output(
        r#"
        fn main() {
            let x = 2_u32;
            assert!(x == 2, "x was {}", x);
            assert!(x == 2, "unused",);
            println!("{}", 1);
        }
        "#,
        "1",
    );
    assert_error!(
        r#"
        fn main() {
            let x = 2_u32;
            assert!(x == 3, "x was {}, not {}", x, 3);
        }
        "#,
        rustc: { compile: ok, run: fail },
        @r#"
    Error: panicked: x was 2, not 3
       ╭─[ main.rs:3:5 ]
       │
     3 │     assert!(x == 3, "x was {}, not {}", x, 3);
       │     ───┬──
       │        ╰──── panicked here
    ───╯
    "#
    );
}

/// The condition is negated as a whole, and is an expression like any other: it can hold
/// macros of its own, and the assertion can stand where a value is expected.
#[test]
fn assert_condition_is_one_expression() {
    assert_output(
        r#"
        fn main() {
            let x = 2_u32;
            assert!(x == 1 || x == 2);
            assert!(format!("{}", x) == "2");
            let unit: () = assert!(true);
            if x > 1 {
                assert!(x != 0)
            } else {
                assert!(false)
            }
            println!("{:?}", unit);
        }
        "#,
        "()",
    );
}

#[test]
fn assert_condition_must_be_bool() {
    assert_error!(
        r#"
        fn main() {
            assert!(1_u32);
        }
        "#,
        rustc: [
            "mismatched types",
            "expected `bool`, found `u32`",
        ],
        @"
    Error: type mismatch: expected `bool`, provided `u32`
       ╭─[ main.rs:2:13 ]
       │
     2 │     assert!(1_u32);
       │             ──┬──
       │               ╰──── type mismatch
    ───╯
    "
    );
}

#[test]
fn assert_eq_success() {
    assert_output(
        r#"
        #[derive(Debug)]
        struct Point {
            x: u32,
        }
        impl PartialEq for Point {
            fn eq(&self, other: &Point) -> bool {
                self.x == other.x
            }
        }
        fn next(counter: &mut u32) -> u32 {
            *counter += 1;
            *counter
        }

        fn main() {
            let x = 2_u32;
            assert_eq!(x, 2);
            // Each operand is borrowed as a whole.
            assert_eq!(x + 1, 1 + x);
            assert_eq!(x, 2, "x was {}", x);
            assert_eq!(x, 2,);
            assert_eq!(Point { x: 1 }, Point { x: 1 });
            assert_eq!("a", "a");
            // Each operand is evaluated once.
            let mut counter = 0;
            assert_eq!(next(&mut counter), 1);
            println!("{}", counter);
        }
        "#,
        "1",
    );
}

#[test]
fn assert_eq_failure_shows_both_sides() {
    assert_error!(
        r#"
        #[derive(Debug)]
        struct Point {
            x: u32,
        }
        impl PartialEq for Point {
            fn eq(&self, other: &Point) -> bool {
                self.x == other.x
            }
        }

        fn main() {
            assert_eq!(Point { x: 1 }, Point { x: 2 });
        }
        "#,
        rustc: { compile: ok, run: fail },
        @"
    Error: panicked: assertion `left == right` failed
      left: Point { x: 1 }
     right: Point { x: 2 }
        ╭─[ main.rs:12:5 ]
        │
     12 │     assert_eq!(Point { x: 1 }, Point { x: 2 });
        │     ────┬────
        │         ╰────── panicked here
    ────╯
    "
    );
}

#[test]
fn assert_eq_failure_with_message() {
    assert_error!(
        r#"
        fn main() {
            let x = 2_u32;
            assert_eq!(x + 1, 4, "sum of {x} and {}", 1);
        }
        "#,
        rustc: { compile: ok, run: fail },
        @r#"
    Error: panicked: assertion `left == right` failed: sum of 2 and 1
      left: 3
     right: 4
       ╭─[ main.rs:3:5 ]
       │
     3 │     assert_eq!(x + 1, 4, "sum of {x} and {}", 1);
       │     ────┬────
       │         ╰────── panicked here
    ───╯
    "#
    );
}

/// What is compared has to be `Debug`, to be shown when the assertion fails.
#[test]
fn assert_eq_operands_must_be_debug() {
    assert_error!(
        r#"
        struct Opaque;
        impl PartialEq for Opaque {
            fn eq(&self, other: &Opaque) -> bool {
                true
            }
        }

        fn main() {
            assert_eq!(Opaque, Opaque);
        }
        "#,
        rustc: "`Opaque` doesn't implement `Debug`",
        @"
    Error: the trait bound `crate::Opaque: core::marker::FnPtr` is not satisfied
            ╭─[ main.rs:9:5 ]
            │
          9 │     assert_eq!(Opaque, Opaque);
            │     ────┬────
            │         ╰────── trait bound not satisfied
            │
            ├─[ core.rs:999:9 ]
            │
            │         args: Option<fmt::Arguments<'_>>) -> ! where T: fmt::Debug + ?Sized,
            │                                                         ─────┬────
            │                                                              ╰────── required by this bound in function `assert_failed`
            │
            ├─[ core.rs:999:9 ]
            │
            │     impl<F: FnPtr> fmt::Debug for F {
            │             ──┬──
            │               ╰──── required by this bound
    ────────╯
    "
    );
}

#[test]
fn assert_eq_operands_must_be_comparable() {
    assert_error!(
        r#"
        fn main() {
            assert_eq!(1_u32, true);
        }
        "#,
        rustc: [
            "mismatched types",
            "expected `u32`, found `bool`",
        ],
        @"
    Error: type mismatch: expected `u32`, provided `bool`
       ╭─[ main.rs:2:5 ]
       │
     2 │     assert_eq!(1_u32, true);
       │     ────┬────
       │         ╰────── type mismatch
    ───╯
    "
    );
}

#[test]
fn assert_arguments_must_parse() {
    assert_error!(
        r#"
        fn main() {
            assert_eq!(1_u32);
        }
        "#,
        rustc: "unexpected end of macro invocation",
        @"
    Error: expected `,`
       ╭─[ main.rs:2:5 ]
       │
     2 │     assert_eq!(1_u32);
       │     ────────┬────────
       │             ╰────────── invalid syntax
    ───╯
    "
    );
}
