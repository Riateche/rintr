use rintr::Interpreter;

#[test]
fn test_plus() -> anyhow::Result<()> {
    let mut interpreter = Interpreter::new();
    interpreter.set_capture_stdout(true);
    interpreter.execute_file("./tests/inputs/plus.rs")?;
    let stdout = str::from_utf8(interpreter.stdout())?;
    assert_eq!(stdout, "5\n");
    Ok(())
}
