use rintr::{Interpreter, suppress_color};

#[test]
fn token_error() -> anyhow::Result<()> {
    rintr::tracing::init_for_test();
    let mut interpreter = Interpreter::new();
    let err = interpreter
        .execute_str(Some("main.rs".into()), "fn main}{")
        .unwrap_err();
    let rendered = suppress_color(|| err.to_string());
    assert!(
        rendered.contains(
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
    rintr::tracing::init_for_test();
    let mut interpreter = Interpreter::new();
    let err = interpreter
        .execute_str(Some("main.rs".into()), "fn \"main✌🏿\"}{")
        .unwrap_err();
    let rendered = suppress_color(|| err.to_string());
    // error should point at "}"
    assert!(
        rendered.contains(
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
