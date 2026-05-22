use rintr::Interpreter;

#[test]
fn normal_method_call() -> anyhow::Result<()> {
    let mut interpreter = Interpreter::new();
    interpreter.set_capture_stdout(true);
    interpreter.execute_str(
        None,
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

    let stdout = str::from_utf8(interpreter.stdout())?;
    assert_eq!(stdout, "6\n");
    Ok(())
}

#[test]
fn method_call_without_receiver() {
    let mut interpreter = Interpreter::new();
    interpreter.set_capture_stdout(true);
    let result = interpreter.execute_str(
        None,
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
    );
    let error = result.expect_err("interpreter should return an error");
    assert!(error.to_string().contains("method without receiver"));
}
