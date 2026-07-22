use crate::runner::assert_output;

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
