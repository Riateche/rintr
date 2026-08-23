use crate::runner::assert_output;

#[test]
#[ignore]
fn string() {
    assert_output(
        r#"
        fn main() {
            let a = alloc::string::String::new();
            //println!("{}", a.len());
            println!("{}", 1);
        }
        "#,
        "1",
    );
}
