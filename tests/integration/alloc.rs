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
/// builds but nothing can yet consume. What has to land first: an `Option<NonZero<u32>>`
/// is laid out in 8 bytes rather than in the 4 its niche allows, so `core`'s
/// `transmute_unchecked` from a `u32` to one fails with "invalid transmute", which is as far
/// as it gets today.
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
