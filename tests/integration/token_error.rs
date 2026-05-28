use crate::runner::execute_expecting_error;

#[test]
fn token_error() -> anyhow::Result<()> {
    execute_expecting_error(
        "fn main}{",
        r#"Error: syntax error
   ╭─[ main.rs:1:8 ]
   │
 1 │ fn main}{
   │        │
   │        ╰─ syntax error
───╯
"#,
    )
}

#[test]
fn token_error_non_ascii() -> anyhow::Result<()> {
    // error should point at "}"
    execute_expecting_error(
        "fn \"main✌🏿\"}{",
        r#"Error: syntax error
   ╭─[ main.rs:1:12 ]
   │
 1 │ fn "main✌🏿"}{
   │             │
   │             ╰─ syntax error
───╯
"#,
    )
}
