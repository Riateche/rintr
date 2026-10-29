//! Tests for the `format_args!` expansion.
//!
//! The byte template itself is checked in `src/macros/format_args.rs`, against the one
//! `rustc` builds for the same invocation. These tests cover what the rest of the pipeline
//! makes of the expansion: that it analyzes and lowers, that the literal-only form really
//! produces the string, and that a format string the parser rejects says why.
//!
//! What the expansion produces is mostly asserted on through the lowered body rather than by
//! running it, because an `Arguments` with placeholders cannot be formatted yet:
//! `core::fmt::write` takes a `&mut dyn Write`, and there are no trait objects. See
//! `string_format_display_placeholder` in `alloc.rs`. What *can* be observed is
//! `Arguments::as_str`, which is covered below.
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
        let _return: ();
        let _low1: core::fmt::Arguments;
        let _low2: u8;
        let _low3: u8;
        let _low4: u8;
        let _low5: u8;
        let _low6: u8;
        let _low7: u8;
        let _low8: u8;
        let _low9: u8;
        let _low10: u8;
        let _low11: u8;
        let _low12: [u8; 10];
        let _low13: &[u8; 10];
        let _low14: &u32;
        let _low15: core::fmt::rt::Argument;
        let _low16: [core::fmt::rt::Argument; 1];
        let _low17: &[core::fmt::rt::Argument; 1];
        let _low18: ();

        {
            {
                _low2 = 3u8;
                _low3 = b'a';
                _low4 = b'b';
                _low5 = b'c';
                _low6 = 192u8;
                _low7 = 3u8;
                _low8 = b'd';
                _low9 = b'e';
                _low10 = b'f';
                _low11 = 0u8;
                _low12 = [_low2, _low3, _low4, _low5, _low6, _low7, _low8, _low9, _low10, _low11];
                _low13 = &_low12;
                _low14 = &x;
                _low15 = core::fmt::rt::{impl}::new_display(_low14);
                _low16 = [_low15];
                _low17 = &_low16;
                _low1 = core::fmt::{impl}::new(_low13, _low17);
                drop _low17, _low16, _low15, _low14, _low13, _low12, _low11, _low10, _low9, _low8, _low7, _low6, _low5, _low4, _low3, _low2;
            }
            _low18 = crate::take(_low1);
            drop _low18, _low1;
        }
        drop x;
    }
    "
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
        let _return: ();
        let _low1: core::fmt::Arguments;
        let _low2: u8;
        let _low3: u8;
        let _low4: u8;
        let _low5: u8;
        let _low6: u8;
        let _low7: u8;
        let _low8: u8;
        let _low9: u8;
        let _low10: u8;
        let _low11: [u8; 9];
        let _low12: &[u8; 9];
        let _low13: &u32;
        let _low14: core::fmt::rt::Argument;
        let _low15: &u32;
        let _low16: core::fmt::rt::Argument;
        let _low17: [core::fmt::rt::Argument; 2];
        let _low18: &[core::fmt::rt::Argument; 2];
        let _low19: ();

        {
            {
                _low2 = 195u8;
                _low3 = 32u8;
                _low4 = 0u8;
                _low5 = 0u8;
                _low6 = 40u8;
                _low7 = 8u8;
                _low8 = 0u8;
                _low9 = 192u8;
                _low10 = 0u8;
                _low11 = [_low2, _low3, _low4, _low5, _low6, _low7, _low8, _low9, _low10];
                _low12 = &_low11;
                _low13 = &x;
                _low14 = core::fmt::rt::{impl}::new_display(_low13);
                _low15 = &x;
                _low16 = core::fmt::rt::{impl}::new_lower_hex(_low15);
                _low17 = [_low14, _low16];
                _low18 = &_low17;
                _low1 = core::fmt::{impl}::new(_low12, _low18);
                drop _low18, _low17, _low16, _low15, _low14, _low13, _low12, _low11, _low10, _low9, _low8, _low7, _low6, _low5, _low4, _low3, _low2;
            }
            _low19 = crate::take(_low1);
            drop _low19, _low1;
        }
        drop x;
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
        let _return: ();
        let _low1: core::fmt::Arguments;
        let _low2: u8;
        let _low3: u8;
        let _low4: u8;
        let _low5: u8;
        let _low6: u8;
        let _low7: u8;
        let _low8: u8;
        let _low9: u8;
        let _low10: [u8; 8];
        let _low11: &[u8; 8];
        let _low12: &u32;
        let _low13: core::fmt::rt::Argument;
        let _low14: &usize;
        let _low15: core::fmt::rt::Argument;
        let _low16: [core::fmt::rt::Argument; 2];
        let _low17: &[core::fmt::rt::Argument; 2];
        let _low18: ();

        {
            {
                _low2 = 211u8;
                _low3 = 32u8;
                _low4 = 0u8;
                _low5 = 0u8;
                _low6 = 104u8;
                _low7 = 1u8;
                _low8 = 0u8;
                _low9 = 0u8;
                _low10 = [_low2, _low3, _low4, _low5, _low6, _low7, _low8, _low9];
                _low11 = &_low10;
                _low12 = &x;
                _low13 = core::fmt::rt::{impl}::new_display(_low12);
                _low14 = &w;
                _low15 = core::fmt::rt::{impl}::from_usize(_low14);
                _low16 = [_low13, _low15];
                _low17 = &_low16;
                _low1 = core::fmt::{impl}::new(_low11, _low17);
                drop _low17, _low16, _low15, _low14, _low13, _low12, _low11, _low10, _low9, _low8, _low7, _low6, _low5, _low4, _low3, _low2;
            }
            _low18 = crate::take(_low1);
            drop _low18, _low1;
        }
        drop w, x;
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
        let _return: ();
        let _low1: core::fmt::Arguments;
        let _low2: u8;
        let _low3: u8;
        let _low4: u8;
        let _low5: u8;
        let _low6: u8;
        let _low7: [u8; 5];
        let _low8: &[u8; 5];
        let _low9: &u32;
        let _low10: core::fmt::rt::Argument;
        let _low11: &u32;
        let _low12: core::fmt::rt::Argument;
        let _low13: [core::fmt::rt::Argument; 2];
        let _low14: &[core::fmt::rt::Argument; 2];
        let _low15: ();

        {
            {
                _low2 = 192u8;
                _low3 = 1u8;
                _low4 = 32u8;
                _low5 = 192u8;
                _low6 = 0u8;
                _low7 = [_low2, _low3, _low4, _low5, _low6];
                _low8 = &_low7;
                _low9 = &x;
                _low10 = core::fmt::rt::{impl}::new_display(_low9);
                _low11 = &x;
                _low12 = core::fmt::rt::{impl}::new_lower_hex(_low11);
                _low13 = [_low10, _low12];
                _low14 = &_low13;
                _low1 = core::fmt::{impl}::new(_low8, _low14);
                drop _low14, _low13, _low12, _low11, _low10, _low9, _low8, _low7, _low6, _low5, _low4, _low3, _low2;
            }
            _low15 = crate::take(_low1);
            drop _low15, _low1;
        }
        drop x;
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
fn argument_formatted_two_ways_must_be_a_path() {
    assert_error!(
        r#"
        fn main() {
            let _ = format_args!("{0} {0:x}", 1 + 1);
        }
        "#,
        @r#"
    Error: unsupported argument used by two placeholders that format it differently; bind it to a variable first
       ╭─[ main.rs:2:39 ]
       │
     2 │     let _ = format_args!("{0} {0:x}", 1 + 1);
       │                                ──┬─   ┬
       │                                  │    ╰── unsupported
       │                                  │
       │                                  ╰─────── this placeholder needs a second copy of it
    ───╯
    "#
    );
}
