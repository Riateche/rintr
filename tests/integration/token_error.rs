use {crate::runner::execute_expecting_error, insta::assert_snapshot};

#[test]
fn token_error() {
    let error = execute_expecting_error("fn main}{");
    assert_snapshot!(error, @r#"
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
    let error = execute_expecting_error("fn \"main✌🏿\"}{");
    assert_snapshot!(error, @r#"
    Error: syntax error
       ╭─[ main.rs:1:12 ]
       │
     1 │ fn "main✌🏿"}{
       │             │
       │             ╰─ syntax error
    ───╯
    "#);
}
