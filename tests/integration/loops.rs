use crate::runner::execute;

#[test]
fn basic_loop() {
    assert_eq!(
        execute(
            r#"
            fn main() {
                let mut i = 0_u32;
                while i < 5_u32 {
                    println!("{}", i);
                    i = i + 1_u32;
                }
            }
            "#,
        ),
        "0\n1\n2\n3\n4\n"
    );
}

#[test]
fn loop_break() {
    assert_eq!(
        execute(
            r#"
            fn main() {
                let mut i = 0_u32;
                while i < 5_u32 {
                    if i == 3_u32 {
                        break;
                    }
                    println!("{}", i);
                    i = i + 1_u32;
                }
            }
            "#,
        ),
        "0\n1\n2\n"
    );
}

#[test]
fn loop_continue() {
    assert_eq!(
        execute(
            r#"
            fn main() {
                let mut i = 0_u32;
                while i < 5_u32 {
                    i = i + 1_u32;
                    if i == 3_u32 {
                        continue;
                    }
                    println!("{}", i);
                }
            }
            "#,
        ),
        "1\n2\n4\n5\n"
    );
}
