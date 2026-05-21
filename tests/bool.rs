use rintr::Interpreter;

#[test]
fn test_bool() -> anyhow::Result<()> {
    let mut interpreter = Interpreter::new();
    interpreter.set_capture_stdout(true);
    interpreter.execute_file("./tests/inputs/bool.rs")?;
    let stdout = str::from_utf8(interpreter.stdout())?;
    assert_eq!(stdout, "true\n");
    Ok(())
}
