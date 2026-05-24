use {crate::runner::execute_expecting_error, rintr::suppress_color};

#[test]
fn token_error() -> anyhow::Result<()> {
    let err = execute_expecting_error("fn main}{")?;
    assert!(
        suppress_color(|| err.to_string()).contains(
            r#"
   ╭─[ main.rs:1:8 ]
   │
 1 │ fn main}{
   │        │
   │        ╰─ syntax error
───╯"#
        ),
        "actual error: {err}"
    );
    Ok(())
}

#[test]
fn token_error_non_ascii() -> anyhow::Result<()> {
    let err = execute_expecting_error("fn \"main✌🏿\"}{")?;
    // error should point at "}"
    assert!(
        suppress_color(|| err.to_string()).contains(
            r#"
   ╭─[ main.rs:1:12 ]
   │
 1 │ fn "main✌🏿"}{
   │             │
   │             ╰─ syntax error
───╯"#
        ),
        "actual error: {err}"
    );
    Ok(())
}
