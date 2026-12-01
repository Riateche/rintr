use {
    crate::{runner::execute_expecting_error, rustc::Expect},
    insta::assert_snapshot,
};

#[test]
fn token_error() {
    assert_snapshot!(execute_expecting_error(
    r#"
    fn main}{
    "#, Expect::compile_error(&["unexpected closing delimiter: `}`"])),

    @r#"
    Error: syntax error
       ╭─[ main.rs:1:8 ]
       │
     1 │ fn main}{
       │        │
       │        ╰─ syntax error
    ───╯
    "#);
}

#[test]
fn token_error_non_ascii() {
    // error should point at "}"
    // (but it may not visually align, depending on how it's handled on output)
    assert_snapshot!(execute_expecting_error(
    r#"
    fn "main✌🏿"}{
    "#, Expect::compile_error(&["unexpected closing delimiter: `}`"])),

    @r#"
    Error: syntax error
       ╭─[ main.rs:1:12 ]
       │
     1 │ fn "main✌🏿"}{
       │             │
       │             ╰─ syntax error
    ───╯
    "#);
}
