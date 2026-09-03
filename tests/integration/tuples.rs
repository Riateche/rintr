//! Tuple values: construction, field access, destructuring and printing.
//!
//! Tuple *types* can only be written as `()`; a non-unit tuple type annotation such as
//! `let t: (u32, u64)` is not supported yet, so every tuple here is inferred.

use crate::{assert_error, runner::assert_output};

#[test]
fn tuples() {
    assert_output(
        r#"
        fn main() {
            let a = (2, true);
            println!("{}", a.0);
            println!("{}", a.1);
        }
        "#,
        "
        2
        true
        ",
    );
}

#[test]
fn unit_value() {
    assert_output(
        r#"
        fn main() {
            let u = ();
            println!("{}", u);
            let annotated: () = ();
            println!("{}", annotated);
        }
        "#,
        "
        ()
        ()
        ",
    );
}

#[test]
fn single_element_tuple() {
    assert_output(
        r#"
        fn main() {
            let t = (1_u32,);
            println!("{}", t.0);
            println!("{}", t);
        }
        "#,
        "
        1
        (1,)
        ",
    );
}

// Printing the whole tuple walks the fields by byte offset, unlike `t.0` / `t.1` which
// resolve each offset independently.
#[test]
fn print_whole_tuple() {
    assert_output(
        r#"
        fn main() {
            let t = (1_u8, 2_u32, 3_u64);
            println!("{}", t);
        }
        "#,
        "(1, 2, 3)",
    );
}

#[test]
fn tuple_field_access_at_nonzero_offset() {
    assert_output(
        r#"
        fn main() {
            let t = (1_u8, 2_u32, 3_u64);
            println!("{}", t.0);
            println!("{}", t.1);
            println!("{}", t.2);
        }
        "#,
        "
        1
        2
        3
        ",
    );
}

#[test]
fn nested_tuple() {
    assert_output(
        r#"
        fn main() {
            let t = (1_u32, (2_u32, 3_u64));
            println!("{}", t.0);
            println!("{}", t.1.0);
            println!("{}", t.1.1);
            println!("{}", t);
        }
        "#,
        "
        1
        2
        3
        (1, (2, 3))
        ",
    );
}

#[test]
fn tuple_destructuring() {
    assert_output(
        r#"
        fn main() {
            let (a, b, c) = (1_u8, 2_u32, 3_u64);
            println!("{}", a);
            println!("{}", b);
            println!("{}", c);
        }
        "#,
        "
        1
        2
        3
        ",
    );
}

#[test]
fn nested_tuple_destructuring() {
    assert_output(
        r#"
        fn main() {
            let ((a, b), c) = ((1_u32, 2_u64), 3_u8);
            println!("{}", a);
            println!("{}", b);
            println!("{}", c);
        }
        "#,
        "
        1
        2
        3
        ",
    );
}

#[test]
fn tuple_field_assignment() {
    assert_output(
        r#"
        fn main() {
            let mut t = (1_u8, 2_u32);
            t.1 = 9_u32;
            println!("{}", t.0);
            println!("{}", t.1);
            println!("{}", t);
        }
        "#,
        "
        1
        9
        (1, 9)
        ",
    );
}

#[test]
fn tuple_inside_struct() {
    assert_output(
        r#"
        struct S { n: u8 }
        fn main() {
            let t = (S { n: 1_u8 }, 2_u32);
            println!("{}", t.0.n);
            println!("{}", t.1);
        }
        "#,
        "
        1
        2
        ",
    );
}

#[test]
fn tuple_has_no_such_field() {
    assert_error!(
        r#"
        fn main() {
            let t = (1_u32, 2_u64);
            println!("{}", t.5);
        }
        "#,
        @r#"
    Error: no field `5` on tuple `(u32, u64)`
       ╭─[ main.rs:3:20 ]
       │
     3 │     println!("{}", t.5);
       │                    ┬
       │                    ╰── unknown field
    ───╯
    "#
    );
}

#[test]
fn tuple_cannot_be_dereferenced() {
    assert_error!(
        r#"
        fn main() {
            let t = (1_u32, 2_u64);
            let _x = *t;
        }
        "#,
        @"
    Error: tuple `(u32, u64)` cannot be dereferenced
       ╭─[ main.rs:3:14 ]
       │
     3 │     let _x = *t;
       │              ─┬
       │               ╰── not a reference
    ───╯
    "
    );
}
