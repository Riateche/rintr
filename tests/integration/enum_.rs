use {
    crate::{
        assert_error,
        runner::{assert_output, execute_expecting_error},
    },
    insta::assert_snapshot,
};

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
        │           ╰── this is not a method
    ────╯
    "#
    );
}
