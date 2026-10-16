use crate::runner::assert_output;

#[test]
fn simple_closure() {
    assert_output(
        r#"
        fn main() {
            let a = || 1;
            println!("{}", a());
        }
        "#,
        "
        1
        ",
    );
}

#[test]
fn closure_with_arg() {
    assert_output(
        r#"
        fn main() {
            let a = |x| x + 1;
            println!("{}", a(2));
        }
        "#,
        "
        3
        ",
    );
}
