//! Tests for `println!`, which expands to the formatted text handed to
//! `core::__rintr::println`.

use crate::runner::assert_output;

#[test]
fn literal_only() {
    assert_output(
        r#"
        fn main() {
            println!("abc");
        }
        "#,
        "abc",
    );
}

#[test]
fn placeholders() {
    assert_output(
        r#"
        fn main() {
            let x: u32 = 1;
            let y: u64 = 23;
            println!("x = {}, y = {y}, {}", x, "z");
        }
        "#,
        "x = 1, y = 23, z",
    );
}

#[test]
fn no_arguments_prints_an_empty_line() {
    assert_output(
        r#"
        fn main() {
            println!("a");
            println!();
            println!("b");
        }
        "#,
        "
        a

        b
        ",
    );
}

/// The invocation is an expression of type `()`, so it can stand where a value is expected,
/// and its arguments may be macros of their own.
#[test]
fn as_expression_with_nested_macros() {
    assert_output(
        r#"
        fn main() {
            let x: u32 = 5;
            let unit: () = println!("{}", format!("<{}>", x));
            if x > 1 {
                println!("big")
            } else {
                println!("small")
            }
            unit
        }
        "#,
        "
        <5>
        big
        ",
    );
}

#[test]
fn user_display_impl() {
    assert_output(
        r#"
        struct Point {
            x: u32,
            y: u32,
        }

        impl core::fmt::Display for Point {
            fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
                f.write_fmt(format_args!("({}, {})", self.x, self.y))
            }
        }

        fn main() {
            let point = Point { x: 1, y: 2 };
            println!("{point}");
        }
        "#,
        "(1, 2)",
    );
}

/// `{:?}` on a list goes through `DebugList::entries`, which is generic over what it
/// iterates and hands each item on as a `&dyn Debug`.
#[test]
fn debug_of_lists() {
    assert_output(
        r#"
        fn main() {
            let a = [1_u32, 2, 3];
            println!("{:?}", a);
            println!("{:?}", &a[1..]);
            println!("{:?}", [[1_u8, 2], [3, 4]]);
            println!("{:?}", [(); 2]);
            let empty: [bool; 0] = [];
            println!("{:?}", empty);
            println!("{:?}", (Some(&a[..1]), None::<u8>));
        }
        "#,
        "
        [1, 2, 3]
        [2, 3]
        [[1, 2], [3, 4]]
        [(), ()]
        []
        (Some([1]), None)
        ",
    );
}
