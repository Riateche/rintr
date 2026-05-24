use crate::runner::{execute, execute_expecting_error};

#[test]
fn normal_method_call() -> anyhow::Result<()> {
    let stdout = execute(
        r#"
impl u32 {
    fn foo(self, a: u32) -> u32 {
        self + 3_u32 + a
    }
}

fn main() {
    println!("{}", 1_u32.foo(2_u32));
}
"#,
    )?;
    assert_eq!(stdout, "6\n");
    Ok(())
}

#[test]
fn method_call_without_receiver() -> anyhow::Result<()> {
    let err = execute_expecting_error(
        r#"
impl u32 {
    fn foo(a: u32) -> u32 {
        self + 3_u32 + a
    }
}

fn main() {
    println!("{}", 1_u32.foo(2_u32));
}
"#,
    )?;
    assert!(
        err.to_string().contains("method without receiver"),
        "actual error: {err}"
    );
    Ok(())
}
