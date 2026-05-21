use rintr::Interpreter;

#[test]
#[ignore]
fn core_tests() -> anyhow::Result<()> {
    let mut interpreter = Interpreter::new();
    interpreter.set_capture_stdout(true);
    interpreter.set_run_tests(true);
    interpreter.execute_file("./tests/rust_repo/library/coretests/tests/bool.rs")?;
    Ok(())
}
