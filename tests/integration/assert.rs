use crate::runner::{assert_output, execute};

#[test]
fn assert_success() {
    assert_output(
        r#"
        fn main() {
            assert!(true);
            println_old!("{}", 1);
        }
        "#,
        "1",
    );

    assert_output(
        r#"
        fn main() {
            let a = true;
            assert!(a);
            println_old!("{}", 1);
        }
        "#,
        "1",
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
