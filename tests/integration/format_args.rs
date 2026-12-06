//! Tests for the `format_args!` expansion.
//!
//! The byte template itself is checked in `src/macros/format_args.rs`, against the one
//! `rustc` builds for the same invocation. These tests cover what the rest of the pipeline
//! makes of the expansion: that it analyzes and lowers, that the literal-only form really
//! produces the string, and that a format string the parser rejects says why.
//!
//! What the expansion produces is mostly asserted on through the lowered body rather than by
//! running it; formatting an `Arguments` with placeholders end to end is
//! `string_format_display_placeholder` in `alloc.rs`. Also observed here are
//! `Arguments::as_str` and `estimated_capacity`, both covered below -- the latter walks the
//! template, so it is what checks that the bytes are still there to walk.
//!
//! The invocations below hand the `Arguments` straight to a function, which is the one shape
//! whose temporaries are certain to outlive it: `rustc` extends them with `super let`, which
//! is not syntax the expansion can emit, so binding the result with `let` and using it in a
//! later statement leaves the template behind. That costs nothing today, because the types
//! involved have no `Drop` and the memory is not reused, but it is why these tests do not
//! write it that way.

use crate::{assert_body, assert_error, runner::assert_output};

/// `{{` and `}}` are unescaped into the template, so a format string that is nothing but
/// escapes is still the literal-only `Arguments` -- of the text it stands for, not of the
/// text as written.
#[test]
fn escaped_braces_are_unescaped() {
    assert_output(
        r#"
        extern crate alloc;

        fn main() {
            let string = alloc::fmt::format(format_args!("a{{b}}c"));
            println!("{}", string.len());
            println!("{}", string.as_str());
        }
        "#,
        "
        5
        a{b}c
        ",
    );
}

/// A placeholder turns the expansion into `Arguments::new`: a byte template, and one
/// `rt::Argument` per pair of argument and formatting function. The template below is
/// `03 'abc' C0 03 'def' 00` -- a literal piece, a default placeholder, another piece, and
/// the terminator.
#[test]
fn placeholder_builds_a_template() {
    assert_body!(
        r#"
        fn take(_args: core::fmt::Arguments<'_>) {}

        fn show(x: u32) {
            take(format_args!("abc{}def", x));
        }

        fn main() {}
        "#,
        "show",
        @"
    fn show(x: u32) -> () {
        let __rintr_args: (&u32,);
        let __rintr_slots: [core::fmt::rt::Argument; 1];
        let _return: ();
        let _low1: core::fmt::Arguments;
        let _low2: &u32;
        let _low3: core::fmt::rt::Argument;
        let _low4: *const [u8; 10];
        let _low5: &[u8; 10];
        let _low6: &[core::fmt::rt::Argument; 1];
        let _low7: ();
        flags __rintr_args.0;

        {
            _low2 = &x;
            __rintr_args = (_low2);
            _low3 = core::fmt::rt::{impl}::new_display(__rintr_args.0);
            __rintr_slots = [_low3];
            {
                _low4 = &raw promoted0;
                _low5 = &(*_low4);
                _low6 = &__rintr_slots;
                _low1 = core::fmt::{impl}::new(_low5, _low6);
                drop _low6, _low5, _low4;
            }
            _low7 = crate::take(_low1);
            drop _low7, __rintr_slots, _low3, __rintr_args, _low2, _low1;
        }
        drop x;
    }

    promoted0:
    fn _() -> [u8; 10] {
        let _return: [u8; 10];
        let _low1: u8;
        let _low2: u8;
        let _low3: u8;
        let _low4: u8;
        let _low5: u8;
        let _low6: u8;
        let _low7: u8;
        let _low8: u8;
        let _low9: u8;
        let _low10: u8;

        _low1 = 3u8;
        _low2 = b'a';
        _low3 = b'b';
        _low4 = b'c';
        _low5 = 192u8;
        _low6 = 3u8;
        _low7 = b'd';
        _low8 = b'e';
        _low9 = b'f';
        _low10 = 0u8;
        _return = [_low1, _low2, _low3, _low4, _low5, _low6, _low7, _low8, _low9, _low10];
        drop _low10, _low9, _low8, _low7, _low6, _low5, _low4, _low3, _low2, _low1;
    }
    "
    );
}

/// Running the template, rather than only lowering it. `estimated_capacity` is the one
/// consumer reachable today that walks the bytes, so it is what proves the template and the
/// slot array still exist when the `Arguments` built from them is read: `03 'abc' C0 03
/// 'def' 00` decodes to six literal bytes and no leading placeholder, which it doubles.
#[test]
fn a_placeholder_template_can_be_walked() {
    assert_output(
        r#"
        #![feature(fmt_internals)]
        fn main() {
            let x: u32 = 1;
            println!("{}", format_args!("abc{}def", x).estimated_capacity());
        }
        "#,
        "12",
    );
}

/// Width, precision and the formatting function all reach the template differently: the
/// first two as fields of the placeholder, the last as the constructor the slot is built
/// with. `{:>8}` is a placeholder with flags and a width; `{:x}` is `new_lower_hex` with no
/// fields at all.
#[test]
fn format_spec_reaches_the_template() {
    assert_body!(
        r#"
        fn take(_args: core::fmt::Arguments<'_>) {}

        fn show(x: u32) {
            take(format_args!("{:>8}{:x}", x, x));
        }

        fn main() {}
        "#,
        "show",
        @"
    fn show(x: u32) -> () {
        let __rintr_args: (&u32, &u32);
        let __rintr_slots: [core::fmt::rt::Argument; 2];
        let _return: ();
        let _low1: core::fmt::Arguments;
        let _low2: &u32;
        let _low3: &u32;
        let _low4: core::fmt::rt::Argument;
        let _low5: core::fmt::rt::Argument;
        let _low6: *const [u8; 9];
        let _low7: &[u8; 9];
        let _low8: &[core::fmt::rt::Argument; 2];
        let _low9: ();
        flags __rintr_args.0, __rintr_args.1;

        {
            _low2 = &x;
            _low3 = &x;
            __rintr_args = (_low2, _low3);
            _low4 = core::fmt::rt::{impl}::new_display(__rintr_args.0);
            _low5 = core::fmt::rt::{impl}::new_lower_hex(__rintr_args.1);
            __rintr_slots = [_low4, _low5];
            {
                _low6 = &raw promoted0;
                _low7 = &(*_low6);
                _low8 = &__rintr_slots;
                _low1 = core::fmt::{impl}::new(_low7, _low8);
                drop _low8, _low7, _low6;
            }
            _low9 = crate::take(_low1);
            drop _low9, __rintr_slots, _low5, _low4, __rintr_args, _low3, _low2, _low1;
        }
        drop x;
    }

    promoted0:
    fn _() -> [u8; 9] {
        let _return: [u8; 9];
        let _low1: u8;
        let _low2: u8;
        let _low3: u8;
        let _low4: u8;
        let _low5: u8;
        let _low6: u8;
        let _low7: u8;
        let _low8: u8;
        let _low9: u8;

        _low1 = 195u8;
        _low2 = 32u8;
        _low3 = 0u8;
        _low4 = 0u8;
        _low5 = 40u8;
        _low6 = 8u8;
        _low7 = 0u8;
        _low8 = 192u8;
        _low9 = 0u8;
        _return = [_low1, _low2, _low3, _low4, _low5, _low6, _low7, _low8, _low9];
        drop _low9, _low8, _low7, _low6, _low5, _low4, _low3, _low2, _low1;
    }
    "
    );
}

/// A dynamic width takes a slot of its own, built with `from_usize` rather than with a
/// formatting function, and the placeholder points at it by index.
#[test]
fn dynamic_width_takes_a_slot() {
    assert_body!(
        r#"
        fn take(_args: core::fmt::Arguments<'_>) {}

        fn show(x: u32, w: usize) {
            take(format_args!("{:1$}", x, w));
        }

        fn main() {}
        "#,
        "show",
        @"
    fn show(x: u32, w: usize) -> () {
        let __rintr_args: (&u32, &usize);
        let __rintr_slots: [core::fmt::rt::Argument; 2];
        let _return: ();
        let _low1: core::fmt::Arguments;
        let _low2: &u32;
        let _low3: &usize;
        let _low4: core::fmt::rt::Argument;
        let _low5: core::fmt::rt::Argument;
        let _low6: *const [u8; 8];
        let _low7: &[u8; 8];
        let _low8: &[core::fmt::rt::Argument; 2];
        let _low9: ();
        flags __rintr_args.0, __rintr_args.1;

        {
            _low2 = &x;
            _low3 = &w;
            __rintr_args = (_low2, _low3);
            _low4 = core::fmt::rt::{impl}::new_display(__rintr_args.0);
            _low5 = core::fmt::rt::{impl}::from_usize(__rintr_args.1);
            __rintr_slots = [_low4, _low5];
            {
                _low6 = &raw promoted0;
                _low7 = &(*_low6);
                _low8 = &__rintr_slots;
                _low1 = core::fmt::{impl}::new(_low7, _low8);
                drop _low8, _low7, _low6;
            }
            _low9 = crate::take(_low1);
            drop _low9, __rintr_slots, _low5, _low4, __rintr_args, _low3, _low2, _low1;
        }
        drop w, x;
    }

    promoted0:
    fn _() -> [u8; 8] {
        let _return: [u8; 8];
        let _low1: u8;
        let _low2: u8;
        let _low3: u8;
        let _low4: u8;
        let _low5: u8;
        let _low6: u8;
        let _low7: u8;
        let _low8: u8;

        _low1 = 211u8;
        _low2 = 32u8;
        _low3 = 0u8;
        _low4 = 0u8;
        _low5 = 104u8;
        _low6 = 1u8;
        _low7 = 0u8;
        _low8 = 0u8;
        _return = [_low1, _low2, _low3, _low4, _low5, _low6, _low7, _low8];
        drop _low8, _low7, _low6, _low5, _low4, _low3, _low2, _low1;
    }
    "
    );
}

#[test]
fn placeholder_without_an_argument() {
    assert_error!(
        r#"
        fn main() {
            let _ = format_args!("{}");
        }
        "#,
        rustc: "1 positional argument in format string, but no arguments were given",
        @r#"
    Error: this placeholder refers to an argument, but none were given
       ╭─[ main.rs:2:28 ]
       │
     2 │     let _ = format_args!("{}");
       │                            ┬
       │                            ╰── invalid format string
    ───╯
    "#
    );
}

#[test]
fn argument_index_out_of_range() {
    assert_error!(
        r#"
        fn main() {
            let _ = format_args!("{2}", 1, 2);
        }
        "#,
        rustc: "invalid reference to positional argument 2 (there are 2 arguments)",
        @r#"
    Error: this placeholder refers to argument 2, but only 2 arguments were given
       ╭─[ main.rs:2:28 ]
       │
     2 │     let _ = format_args!("{2}", 1, 2);
       │                            ┬
       │                            ╰── invalid format string
    ───╯
    "#
    );
}

#[test]
fn unused_argument() {
    assert_error!(
        r#"
        fn main() {
            let _ = format_args!("a", 1);
        }
        "#,
        rustc: "argument never used",
        @r#"
    Error: argument is never used
       ╭─[ main.rs:2:31 ]
       │
     2 │     let _ = format_args!("a", 1);
       │                               ┬
       │                               ╰── unused argument
    ───╯
    "#
    );
}

#[test]
fn unterminated_brace() {
    assert_error!(
        r#"
        fn main() {
            let _ = format_args!("a{");
        }
        "#,
        rustc: "invalid format string: expected `}` but string was terminated",
        @r#"
    Error: unterminated `{` in format string; a literal `{` is written `{{`
       ╭─[ main.rs:2:28 ]
       │
     2 │     let _ = format_args!("a{");
       │                            ┬
       │                            ╰── invalid format string
    ───╯
    "#
    );
}

#[test]
fn unmatched_closing_brace() {
    assert_error!(
        r#"
        fn main() {
            let _ = format_args!("a}");
        }
        "#,
        rustc: "invalid format string: unmatched `}` found",
        @r#"
    Error: unmatched `}` in format string; a literal `}` is written `}}`
       ╭─[ main.rs:2:28 ]
       │
     2 │     let _ = format_args!("a}");
       │                            ┬
       │                            ╰── invalid format string
    ───╯
    "#
    );
}

#[test]
fn unknown_format_trait() {
    assert_error!(
        r#"
        fn main() {
            let _ = format_args!("{:q}", 1);
        }
        "#,
        @r#"
    Error: unknown format trait `q`
       ╭─[ main.rs:2:28 ]
       │
     2 │     let _ = format_args!("{:q}", 1);
       │                            ─┬
       │                             ╰── invalid format string
    ───╯
    "#
    );
}

#[test]
fn positional_argument_after_a_named_one() {
    assert_error!(
        r#"
        fn main() {
            let _ = format_args!("{a}{}", a = 1, 2);
        }
        "#,
        rustc: "positional arguments cannot follow named arguments",
        @r#"
    Error: positional arguments cannot follow named arguments, and `a` is named
       ╭─[ main.rs:2:42 ]
       │
     2 │     let _ = format_args!("{a}{}", a = 1, 2);
       │                                          ┬
       │                                          ╰── positional argument after a named one
    ───╯
    "#
    );
}

/// An implicit capture resolves like any other path, and its span is the name inside the
/// format string -- so the diagnostic points at the placeholder that asked for it.
#[test]
fn implicit_capture_of_a_name_that_does_not_exist() {
    assert_error!(
        r#"
        fn main() {
            let _ = format_args!("{missing}");
        }
        "#,
        rustc: "cannot find value `missing` in this scope",
        @r#"
    Error: cannot find `missing` in current scope
       ╭─[ main.rs:2:28 ]
       │
     2 │     let _ = format_args!("{missing}");
       │                            ───┬───
       │                               ╰───── not found
    ───╯
    "#
    );
}

/// Two placeholders that format one argument differently need two slots, and each slot
/// writes the argument expression into the expansion again -- so a path is required. A path
/// can be written twice without anyone being able to tell; an expression that does something
/// cannot, and there is nowhere to bind it that outlives the `Arguments`.
#[test]
fn argument_formatted_two_ways_takes_two_slots() {
    assert_body!(
        r#"
        fn take(_args: core::fmt::Arguments<'_>) {}

        fn show(x: u32) {
            take(format_args!("{0} {0:x}", x));
        }

        fn main() {}
        "#,
        "show",
        @"
    fn show(x: u32) -> () {
        let __rintr_args: (&u32,);
        let __rintr_slots: [core::fmt::rt::Argument; 2];
        let _return: ();
        let _low1: core::fmt::Arguments;
        let _low2: &u32;
        let _low3: core::fmt::rt::Argument;
        let _low4: core::fmt::rt::Argument;
        let _low5: *const [u8; 5];
        let _low6: &[u8; 5];
        let _low7: &[core::fmt::rt::Argument; 2];
        let _low8: ();
        flags __rintr_args.0;

        {
            _low2 = &x;
            __rintr_args = (_low2);
            _low3 = core::fmt::rt::{impl}::new_display(__rintr_args.0);
            _low4 = core::fmt::rt::{impl}::new_lower_hex(__rintr_args.0);
            __rintr_slots = [_low3, _low4];
            {
                _low5 = &raw promoted0;
                _low6 = &(*_low5);
                _low7 = &__rintr_slots;
                _low1 = core::fmt::{impl}::new(_low6, _low7);
                drop _low7, _low6, _low5;
            }
            _low8 = crate::take(_low1);
            drop _low8, __rintr_slots, _low4, _low3, __rintr_args, _low2, _low1;
        }
        drop x;
    }

    promoted0:
    fn _() -> [u8; 5] {
        let _return: [u8; 5];
        let _low1: u8;
        let _low2: u8;
        let _low3: u8;
        let _low4: u8;
        let _low5: u8;

        _low1 = 192u8;
        _low2 = 1u8;
        _low3 = 32u8;
        _low4 = 192u8;
        _low5 = 0u8;
        _return = [_low1, _low2, _low3, _low4, _low5];
        drop _low5, _low4, _low3, _low2, _low1;
    }
    "
    );
}

/// `Arguments::as_str` distinguishes between a literal-only template and a template with placeholders
/// by the low bit of the `args` pointer: `core::fmt::rt::Argument` has `#[repr(align(2))]`, so
/// it's pointer's lowest bit is always unset.
#[test]
fn literal_only_arguments_are_a_string() {
    assert_output(
        r#"
        fn is_literal(args: core::fmt::Arguments) {
            println!("{}", args.as_str().is_some());
        }

        fn text(args: core::fmt::Arguments) {
            println!("{}", args.as_str().unwrap());
        }

        fn main() {
            let x: u32 = 1;
            is_literal(format_args!("abc"));
            is_literal(format_args!("abc{}def", x));
            is_literal(format_args!("{}", x));
            text(format_args!("abc"));
        }
        "#,
        "
        true
        false
        false
        abc
        ",
    );
}

#[test]
fn argument_formatted_two_ways_is_evaluated_once() {
    assert_output(
        r#"
        fn next(counter: &mut u32) -> u32 {
            *counter += 1;
            *counter
        }
        fn main() {
            let mut counter = 0;
            println!("{0} {0:x} {0:?}", next(&mut counter) + 10);
            println!("{}", counter);
        }
        "#,
        "
        11 b 11
        1
        ",
    );
}

#[test]
fn arguments_bound_by_let_outlive_the_statement() {
    assert_output(
        r#"
        struct D(u32);

        impl Drop for D {
            fn drop(&mut self) {
                println!("drop {}", self.0);
            }
        }

        fn main() {
            let condition = true;
            let args = format_args!("{} {}", D(1).0, 2);
            println!("bound");
            println!("{}", args);
            let nested = format_args!("[{}]", format_args!("{:?}", D(3).0));
            let branch = if condition {
                format_args!("{}", D(4).0)
            } else {
                format_args!("none")
            };
            println!("{} {}", nested, branch);
            println!("{}", D(5).0);
            println!("end");
        }
        "#,
        "
        bound
        1 2
        [3] 4
        5
        drop 5
        end
        drop 4
        drop 3
        drop 1
        ",
    );
}

#[test]
fn arguments_passed_through_a_call_are_not_extended() {
    assert_error!(
        r#"
        fn same<T>(value: T) -> T {
            value
        }

        fn main() {
            let n = 1;
            let args = same(format_args!("{}", n));
            println!("{}", args);
        }
        "#,
        @r#"
    Error: temporary value dropped while borrowed
       ╭─[ main.rs:7:21 ]
       │
     7 │     let args = same(format_args!("{}", n));
       │     ───────────────────┬─┬─────────────────
       │                        │ ╰─────────────────── creates a temporary value which is freed while still in use
       │                        │
       │                        ╰───────────────────── temporary value is freed at the end of this statement
     8 │     println!("{}", args);
       │     ───┬───
       │        ╰───── borrow later used here
    ───╯
    "#
    );
}

#[test]
fn manual_debug_impl() {
    assert_output(
        r#"
        extern crate alloc;

        struct X {
            a: u32,
            b: bool,
        }

        impl core::fmt::Debug for X {
            fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
                f.debug_struct("X")
                    .field("a", &self.a)
                    .field("b", &self.b)
                    .finish()
            }
        }

        fn main() {
            let x = X { a: 2, b: true };
            let s = alloc::fmt::format(format_args!("{:?}", x));
            println!("{}", s.as_str());
        }
        "#,
        "X { a: 2, b: true }",
    );
}
