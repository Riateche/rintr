use rintr::Interpreter;

#[test]
fn enum_print() -> anyhow::Result<()> {
    let mut interpreter = Interpreter::new();
    interpreter.set_capture_stdout(true);
    interpreter.execute_file("./tests/inputs/enum.rs")?;
    let stdout = str::from_utf8(interpreter.stdout())?;
    assert_eq!(stdout, "Add\n");
    Ok(())
}
