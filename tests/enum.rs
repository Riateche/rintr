use rintr::Interpreter;

#[test]
fn enum_print() -> anyhow::Result<()> {
    rintr::tracing::init_for_test();
    let mut interpreter = Interpreter::new();
    interpreter.set_capture_stdout(true);
    interpreter.execute_file("./tests/inputs/enum.rs")?;
    let stdout = str::from_utf8(interpreter.stdout())?;
    assert_eq!(stdout, "Add\n");
    Ok(())
}

#[test]
fn enum_pattern_matching() -> anyhow::Result<()> {
    rintr::tracing::init_for_test();
    let mut interpreter = Interpreter::new();
    interpreter.set_capture_stdout(true);
    interpreter.execute_file("./tests/inputs/enum_match.rs")?;
    let stdout = str::from_utf8(interpreter.stdout())?;
    assert_eq!(stdout, "1\n2\n");
    Ok(())
}
