use crate::{assert_error, runner::assert_output};

#[test]
fn enum_print() {
    assert_output(
        r#"
        enum Operator {
            Add,
            Subtract,
        }

        fn main() {
            let operator = Operator::Add;
            println!("{}", operator);
        }
        "#,
        "Add",
    );
}

#[test]
fn enum_fields_print() {
    assert_output(
        r#"
        enum Operator {
            Add,
            Sub(u32),
            Mul(i32, i32),
            Div { a: u64, b: bool },
        }

        fn main() {
            println!("{}", Operator::Add);
            println!("{}", Operator::Sub(1_u32));
            println!("{}", Operator::Mul(1_i32, 2_i32));
            println!("{}", Operator::Div { a: 13_u64, b: true });
        }
        "#,
        "
        Add
        Sub(1)
        Mul(1, 2)
        Div { a: 13, b: true }
        ",
    );
}

#[test]
fn enum_pattern_matching() {
    assert_output(
        r#"
        enum Operator {
            Add,
            Subtract,
        }

        fn main() {
            let operator = Operator::Add;
            let one = 1_u32;
            let two = 2_u32;

            // Picking the right branch?
            match operator {
                Operator::Subtract => println!("{}", two),
                Operator::Add => println!("{}", one),
            }

            match operator {
                _ => println!("{}", two),
                Operator::Subtract => println!("{}", one),
            }
        }
        "#,
        "
        1
        2
        ",
    );
}

#[test]
fn enum_const() {
    assert_output(
        r#"
        enum Operator {
            Add,
            Subtract,
        }

        impl Operator {
            const X: u32 = 1;
            const Y: Operator = Operator::Add;
        }

        fn main() {
            let operator = Operator::Y;
            let one = Operator::X;
            println!("{}", one);
            println!("{}", operator);
        }
        "#,
        "
        1
        Add
        ",
    );
}

#[test]
fn enum_const_is_not_method() {
    assert_error!(
        r#"
        enum Operator {
            Add,
            Subtract,
        }

        impl Operator {
            const X: u32 = 1;
        }

        fn main() {
            println!("{}", Operator::Add.X());
        }
        "#,
        @r#"
    Error: no method `X` found for enum `crate::Operator` in the current scope
        ╭─[ main.rs:11:34 ]
        │
     11 │     println!("{}", Operator::Add.X());
        │                                  ┬
        │                                  ╰── unresolved name
        │
        ├─[ main.rs:11:34 ]
        │
      7 │     const X: u32 = 1;
        │           ┬
        │           ╰── const `X` is unavailable: this is not a method
    ────╯
    "#
    );
}

#[test]
fn enum_discriminants() {
    // Discriminants are analyzed and evaluated like consts, so they can name other
    // consts and do arithmetic. Their values are not observable yet — casting an enum
    // to an integer is unsupported — but evaluating them must still succeed.
    assert_output(
        r#"
        const BASE: isize = 10;
        enum E {
            A = 5,
            B,
            C = BASE,
            D = 2 + 5,
        }
        fn main() {
            println!("{}", E::A);
            println!("{}", E::C);
            println!("{}", E::D);
        }
        "#,
        "
        A
        C
        D
        ",
    );
}

#[test]
fn enum_discriminant_type_mismatch() {
    assert_error!(
        r#"
        enum E {
            A = true,
        }
        fn main() {
            let e = E::A;
        }
        "#,
        @"
    Error: type mismatch: expected `isize`, provided `bool`
       ╭─[ main.rs:2:9 ]
       │
     2 │     A = true,
       │         ──┬─
       │           ╰─── type mismatch
    ───╯
    "
    );
}

#[test]
fn enum_discriminant_conflict() {
    assert_error!(
        r#"
        const BASE: isize = 10;
        enum E {
            A = 5,
            B,
            C = BASE,
            D = 2 + 3,
        }
        fn main() {
            let e = E::A;
        }
        "#,
        @"
    Error: discriminant value `5` assigned more than once
       ╭─[ main.rs:6:5 ]
       │
     6 │     D = 2 + 3,
       │     ────┬────
       │         ╰────── discriminants must be unique
    ───╯
    "
    );
}
