use crate::runner::assert_output;

#[test]
fn option_some() {
    assert_output(
        r#"
        fn main() {
            let a = Some(1);
            println!("{}", a);
        }
        "#,
        "Some(1)\n",
    );
}
