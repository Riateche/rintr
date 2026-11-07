//! `core::panic::Location` and `#[track_caller]`.
//!
//! Every expected line and column below is the position `rustc` reports for the same program.
//! `assert_output` strips the leading blank line and the common indent, so a line number counts
//! from `use` or `fn` and a column from the dedented text.

use crate::runner::assert_output;

#[test]
fn caller_location() {
    assert_output(
        r#"
        use core::panic::Location;

        fn main() {
            let l = Location::caller();
            println_old!("{}", l.file());
            println_old!("{}", l.line());
            println_old!("{}", l.column());
        }
        "#,
        "
        main.rs
        4
        13
        ",
    );
}

/// A `#[track_caller]` function reports where it was called, so two calls report two places.
#[test]
fn track_caller_function_reports_its_own_call_site() {
    assert_output(
        r#"
        use core::panic::Location;

        #[track_caller]
        fn here() -> &'static Location<'static> {
            Location::caller()
        }

        fn main() {
            let first = here();
            let second = here();
            println_old!("{}", first.line());
            println_old!("{}", second.line());
            println_old!("{}", first.column());
        }
        "#,
        "
        9
        10
        17
        ",
    );
}

/// The location travels through a chain of `#[track_caller]` frames unchanged: what gets
/// reported is the original caller, not the innermost annotated call.
#[test]
fn track_caller_chain_reports_the_original_caller() {
    assert_output(
        r#"
        use core::panic::Location;

        #[track_caller]
        fn outer() -> &'static Location<'static> {
            inner()
        }

        #[track_caller]
        fn inner() -> &'static Location<'static> {
            Location::caller()
        }

        fn main() {
            let l = outer();
            println_old!("{}", l.line());
        }
        "#,
        "14",
    );
}

/// Without the attribute, `Location::caller()` reports the real location of the call inside `plain`.
#[test]
fn plain_function_reports_the_line_inside_itself() {
    assert_output(
        r#"
        use core::panic::Location;

        fn plain() -> &'static Location<'static> {
            Location::caller()
        }

        fn main() {
            let first = plain();
            let second = plain();
            println_old!("{}", first.line());
            println_old!("{}", second.line());
        }
        "#,
        "
        4
        4
        ",
    );
}

/// A method call reports the method name rather than the start of the receiver, which is the
/// position `rustc` points at for `x.unwrap()`.
#[test]
fn method_call_reports_the_method_name() {
    assert_output(
        r#"
        use core::panic::Location;

        struct Probe;

        impl Probe {
            #[track_caller]
            fn location(&self) -> &'static Location<'static> {
                Location::caller()
            }
        }

        fn main() {
            let probe = Probe;
            let l = probe.location();
            println_old!("{}", l.line());
            println_old!("{}", l.column());
        }
        "#,
        "
        14
        19
        ",
    );
}
