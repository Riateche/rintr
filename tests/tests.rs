use rintr::Interpreter;

#[test]
fn basic_test_success() -> anyhow::Result<()> {
    rintr::tracing::init_for_test();
    let mut interpreter = Interpreter::new();
    // interpreter.set_capture_stdout(true);
    interpreter.set_run_tests(true);
    interpreter.execute_file("./tests/inputs/test_success.rs")?;
    let success_on_run = interpreter
        .execute_file("./tests/inputs/test_success.rs")
        .is_ok();

    assert!(success_on_run);
    Ok(())
}

#[test]
fn basic_test_failure() -> anyhow::Result<()> {
    rintr::tracing::init_for_test();
    let mut interpreter = Interpreter::new();
    interpreter.set_run_tests(true);

    let error_on_run = interpreter
        .execute_file("./tests/inputs/test_failure.rs")
        .is_err();

    assert!(error_on_run);
    Ok(())
}

#[test]
fn basic_test_multi() -> anyhow::Result<()> {
    rintr::tracing::init_for_test();
    let mut interpreter = Interpreter::new();
    interpreter.set_run_tests(true);

    let success_on_run = interpreter
        .execute_file("./tests/inputs/test_multi.rs")
        .is_ok();

    assert!(success_on_run);
    Ok(())
}
