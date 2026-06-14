use crate::runner::execute;

#[test]
fn default_int_type() {
    assert_eq!(
        execute(
            r#"
            fn main() {
                let x = 42;
                println!("{}", x);
            }
            "#,
        ),
        "42\n"
    );
}

#[test]
fn infer_int_arg_type() {
    assert_eq!(
        execute(
            r#"
            fn x(arg: u64) {
                println!("{}", arg);
            }
            fn main() {
                x(1_000_000_000_000);
            }
            "#,
        ),
        "1000000000000\n"
    );
}

#[test]
fn infer_int_return_type() {
    assert_eq!(
        execute(
            r#"
            fn x() -> u64 {
                1
            }
            fn main() {
                println!("{}", x());
            }
            "#,
        ),
        "1\n"
    );
}
