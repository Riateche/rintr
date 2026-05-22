use rintr::{Interpreter, suppress_color};

#[test]
fn token_error() -> anyhow::Result<()> {
    let mut interpreter = Interpreter::new();
    let err = interpreter.execute_str("fn main}{").unwrap_err();
    let rendered = suppress_color(|| err.to_string());
    assert!(
        rendered.contains(
            r#"
   ╭─[ <unnamed fragment #1>:1:8 ]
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
