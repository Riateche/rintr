use {crate::runner::execute_expecting_error, insta::assert_snapshot};

#[test]
fn token_error() {
    assert_snapshot!(execute_expecting_error("fn main}{"), @r#"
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
    assert_snapshot!(execute_expecting_error("fn \"main✌🏿\"}{"), @r#"
    Error: syntax error
       ╭─[ main.rs:1:12 ]
       │
     1 │ fn "main✌🏿"}{
       │             │
       │             ╰─ syntax error
    ───╯
    "#);
}
