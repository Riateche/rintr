use crate::runner::assert_output;

#[test]
fn string() {
    assert_output(
        r#"
        fn main() {
            let a = alloc::string::String::new();
            println!("{}", a.len());
        }
        "#,
        "0",
    );
}
