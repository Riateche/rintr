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

/// A `str` behind a wide pointer: dereferencing one and taking a reference again has to put
/// the length back, and the length comes from the place's own size rather than from its type.
#[test]
fn reborrow_str_through_a_pointer() {
    assert_output(
        r#"
        fn main() {
            let s: &str = "hello";
            let reborrowed: &str = &*s;
            println!("{}", reborrowed);
            println!("{}", reborrowed.len());
            let pointer: *const str = s as *const str;
            let restored: &str = unsafe { &*pointer };
            println!("{}", restored);
            println!("{}", restored.len());
            println!("{}", s);
        }
        "#,
        "
        hello
        5
        hello
        5
        hello
        ",
    );
}
