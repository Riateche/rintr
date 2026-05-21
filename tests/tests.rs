use rintr::Interpreter;

#[test]
fn basic_test_success() -> anyhow::Result<()> {
    let mut interpreter = Interpreter::new();
    // interpreter.set_capture_stdout(true);
    interpreter.run_tests("./tests/inputs/test_success.rs")?;
    let success_on_run = interpreter
        .run_tests("./tests/inputs/test_success.rs")
        .is_ok();

    assert!(success_on_run);
    Ok(())
}

#[test]
fn basic_test_failure() -> anyhow::Result<()> {
    let mut interpreter = Interpreter::new();

    let error_on_run = interpreter
        .run_tests("./tests/inputs/test_failure.rs")
        .is_err();

    assert!(error_on_run);
    Ok(())
}

#[test]
fn basic_test_multi() -> anyhow::Result<()> {
    let mut interpreter = Interpreter::new();

    let success_on_run = interpreter
        .run_tests("./tests/inputs/test_multi.rs")
        .is_ok();

    assert!(success_on_run);
    Ok(())
}
