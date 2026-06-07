use crate::runner::execute;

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
