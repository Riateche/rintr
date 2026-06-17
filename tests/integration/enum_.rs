use crate::runner::{execute, strip_code_block};

#[test]
fn enum_print() -> anyhow::Result<()> {
    assert_eq!(
        execute(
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
        ),
        "Add\n"
    );
    Ok(())
}

#[test]
fn enum_fields_print() -> anyhow::Result<()> {
    assert_eq!(
        execute(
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
        ),
        strip_code_block(
            "
            Add
            Sub(1)
            Mul(1, 2)
            Div { a: 13, b: true }
            "
        )
    );
    Ok(())
}

#[test]
fn enum_pattern_matching() -> anyhow::Result<()> {
    assert_eq!(
        execute(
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
        ),
        "1\n2\n"
    );
    Ok(())
}

#[test]
fn enum_const() -> anyhow::Result<()> {
    assert_eq!(
        execute(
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
        ),
        "1\nAdd\n"
    );
    Ok(())
}
