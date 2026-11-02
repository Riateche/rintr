use crate::{assert_error, runner::assert_output};

#[test]
fn string() {
    assert_output(
        r#"
        use alloc::string::String;
        fn main() {
            let a = String::new();
            println!("{}", a.len());
        }
        "#,
        "0",
    );
}

#[test]
fn vec_allocate() {
    assert_output(
        r#"
        use alloc::vec::Vec;
        fn main() {
            let mut v = Vec::new();
            println!("{}", v.len());
            v.push(1);
            println!("{}", v[0]);
            println!("{}", v.len());
        }
        "#,
        "
        0
        1
        1
        ",
    );
}

#[test]
fn string_format_no_placeholders() {
    assert_output(
        r#"
        fn main() {
            let string = alloc::fmt::format(format_args!("abc"));
            println!("{}", string.len());
            println!("{}", string.as_str());
        }
        "#,
        "
        3
        abc
        ",
    );
}

#[test]
fn panic_expanded() {
    assert_error!(
        r#"
        fn main() {
            ::core::panicking::panic_fmt(format_args!("abc"));
        }
        "#,
        @r#"
    Error: panicked: abc
       ╭─[ main.rs:2:5 ]
       │
     2 │     ::core::panicking::panic_fmt(format_args!("abc"));
       │     ──────────────┬─────────────
       │                   ╰─────────────── panicked here
    ───╯
    "#
    );
}

/// Formatting an `Arguments` with placeholders, which the expansion in `src/macros` now
/// builds but nothing can yet consume. In order, what has to land first:
///
/// * `Vec::extend_from_slice` calls `SpecExtend::spec_extend`, which for a `Copy` element runs
///   the `default` impl, and that calls `spec_extend` again with `iter.cloned()`. Both the
///   `I: Iterator<Item = T>` impl and the `I: TrustedLen<Item = T>` one apply to
///   `Cloned<slice::Iter<u8>>`, and both declare `default fn` -- the call fails at execution
///   with "`spec_extend` was not resolved to an implementation", which is as far as it gets
///   today;
/// * `Write::write_fmt`'s default body specializes over `&mut W` with a `default fn`.
///
/// See `tests/integration/format_args.rs` for what does work.
#[test]
#[ignore]
fn string_format_display_placeholder() {
    assert_output(
        r#"
        fn main() {
            let x: u32 = 1;
            let string = alloc::fmt::format(format_args!("abc{}def", x));
            println!("{}", string.len());
            println!("{}", string.as_str());
        }
        "#,
        "
        7
        abc1def
        ",
    );
}
