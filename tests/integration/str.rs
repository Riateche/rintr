use crate::runner::assert_output;

#[test]
fn string_literal() {
    assert_output(
        r#"
        fn main() {
            let s = "abc";
            println!("{}", s.len());
            println!("{}", s);
        }
        "#,
        "
        3
        abc
        ",
    );
}
