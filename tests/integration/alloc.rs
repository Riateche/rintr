use crate::{assert_error, runner::assert_output};

#[test]
fn string() {
    assert_output(
        r#"
        extern crate alloc;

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
        extern crate alloc;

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

/// Growing past the capacity moves the elements to a bigger allocation through
/// `__rust_realloc`, several times over.
#[test]
fn vec_grow_keeps_elements() {
    assert_output(
        r#"
        extern crate alloc;

        use alloc::vec::Vec;
        fn main() {
            let mut v = Vec::new();
            let mut i = 0u32;
            while i < 20 {
                v.push(i * 10);
                i += 1;
            }
            println!("{}", v.len());
            println!("{}", v[0]);
            println!("{}", v[7]);
            println!("{}", v[19]);
        }
        "#,
        "
        20
        0
        70
        190
        ",
    );
}

/// `shrink_to_fit` reallocates to a smaller size, keeping the elements that still fit.
#[test]
fn vec_shrink_to_fit_keeps_elements() {
    assert_output(
        r#"
        extern crate alloc;

        use alloc::vec::Vec;
        fn main() {
            let mut v: Vec<u32> = Vec::with_capacity(16);
            v.push(1);
            v.push(2);
            v.push(3);
            v.shrink_to_fit();
            println!("{}", v.capacity());
            println!("{}", v[0]);
            println!("{}", v[2]);
            v.push(4);
            println!("{}", v[3]);
        }
        "#,
        "
        3
        1
        3
        4
        ",
    );
}

#[test]
fn string_grow_keeps_contents() {
    assert_output(
        r#"
        extern crate alloc;

        use alloc::string::String;
        fn main() {
            let mut s = String::new();
            let mut i = 0u32;
            while i < 10 {
                s.push_str("ab");
                i += 1;
            }
            println!("{}", s.len());
            println!("{}", s.as_str());
        }
        "#,
        "
        20
        abababababababababab
        ",
    );
}

/// Elements moved by a reallocation are still owned by the vector: each is dropped once.
#[test]
fn vec_grow_moves_droppable_elements() {
    assert_output(
        r#"
        extern crate alloc;

        use alloc::vec::Vec;
        struct S(u32);
        impl Drop for S {
            fn drop(&mut self) {
                println!("{}", self.0);
            }
        }
        fn main() {
            let mut v = Vec::new();
            v.push(S(1));
            v.push(S(2));
            v.push(S(3));
            v.push(S(4));
            v.push(S(5));
            println!("{}", 100);
        }
        "#,
        "
        100
        1
        2
        3
        4
        5
        ",
    );
}

#[test]
fn string_format_no_placeholders() {
    assert_output(
        r#"
        extern crate alloc;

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
        #![feature(panic_internals)]
        fn main() {
            ::core::panicking::panic_fmt(format_args!("abc"));
        }
        "#,
        rustc: { compile: ok, run: fail },
        @r#"
    Error: panicked: abc
       ╭─[ main.rs:3:5 ]
       │
     3 │     ::core::panicking::panic_fmt(format_args!("abc"));
       │     ──────────────┬─────────────
       │                   ╰─────────────── panicked here
    ───╯
    "#
    );
}

/// Formatting an `Arguments` with placeholders, as built by the expansion in `src/macros`.
/// `core`'s integer formatting reads its digits out of the `static DECIMAL_PAIRS` table and
/// slices its buffer with `buf.get_unchecked(offset..)`, whose return type is the
/// projection `&<I as SliceIndex<[T]>>::Output`.
///
/// See `tests/integration/format_args.rs` for the expansion itself.
#[test]
fn string_format_display_placeholder() {
    assert_output(
        r#"
        extern crate alloc;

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

#[test]
fn format_macro_no_placeholders() {
    assert_output(
        r#"
        fn main() {
            let string = format!("abc");
            println!("{}", string.as_str());
        }
        "#,
        "abc",
    );
}

/// The arguments are expanded as written, so `format!` can be nested and take a trailing
/// comma.
#[test]
fn format_macro_placeholders() {
    assert_output(
        r#"
        fn main() {
            let x: u32 = 1;
            let y: u32 = 23;
            let string = format!("abc{}def{y}-{}", x, format!("<{}>", y),);
            println!("{}", string.len());
            println!("{}", string.as_str());
        }
        "#,
        "
        14
        abc1def23-<23>
        ",
    );
}

/// `alloc` is not in the extern prelude: it takes an `extern crate alloc;` to name it.
#[test]
fn alloc_needs_extern_crate() {
    assert_error!(
        r#"
        fn main() {
            let v = alloc::vec::Vec::<u8>::new();
            println!("{}", v.len());
        }
        "#,
        rustc: "cannot find module or crate `alloc` in this scope",
        @"
    Error: cannot find `alloc` in current scope
       ╭─[ main.rs:2:13 ]
       │
     2 │     let v = alloc::vec::Vec::<u8>::new();
       │             ──┬──
       │               ╰──── not found
    ───╯
    "
    );
}
