use {anyhow::bail, rintr::Interpreter, std::path::Path};

fn init() -> Interpreter {
    rintr::tracing::init_for_test();
    let mut interpreter = Interpreter::new();
    interpreter.set_capture_stdout(true);
    interpreter
}

/// Execute the code and return stdout.
pub fn execute(code: &str) -> anyhow::Result<String> {
    let mut interpreter = init();
    interpreter.execute_str(Some("main.rs".into()), code)?;
    Ok(str::from_utf8(interpreter.stdout())?.into())
}

pub fn execute_expecting_error(code: &str) -> anyhow::Result<anyhow::Error> {
    match execute(code) {
        Ok(stdout) => bail!(
            "expected failure, but execute was successful\ncode:\n{code}\n\nstdout:\n{stdout}"
        ),
        Err(err) => Ok(err),
    }
}

pub fn execute_file(path: &str) -> anyhow::Result<String> {
    let mut interpreter = init();
    let absolute_path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/integration")
        .join(path);
    interpreter.execute_file(absolute_path)?;
    Ok(str::from_utf8(interpreter.stdout())?.into())
}

pub fn execute_tests_from_file(path: &str) -> anyhow::Result<()> {
    let mut interpreter = init();
    interpreter.set_run_tests(true);
    let absolute_path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/integration")
        .join(path);
    interpreter.execute_file(absolute_path)
}
