use crate::runner::{execute, execute_expecting_no_output};

#[test]
fn assert_success() {
    execute_expecting_no_output(
        r#"
        fn main() {
            assert!(true);
        }
        "#,
    );

    execute_expecting_no_output(
        r#"
        fn main() {
            let a = true;
            assert!(a);
        }
        "#,
    );
}

#[test]
#[should_panic(expected = "assertion failed")]
fn assert_fails() {
    execute(
        r#"
        fn main() {
            assert!(false);
        }
        "#,
    );
}
