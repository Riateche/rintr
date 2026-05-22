use rintr::Interpreter;

#[test]
fn test_plus() -> anyhow::Result<()> {
    rintr::tracing::init_for_test();
    let mut interpreter = Interpreter::new();
    interpreter.set_capture_stdout(true);
    interpreter.execute_file("./tests/inputs/plus.rs")?;
    let stdout = str::from_utf8(interpreter.stdout())?;
    assert_eq!(stdout, "5\n");
    Ok(())
}
