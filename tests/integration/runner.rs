use {
    rintr::{Interpreter, InterpreterBuilder, suppress_color},
    std::path::Path,
};

pub fn init() -> InterpreterBuilder {
    rintr::tracing::init_for_test();
    Interpreter::builder().capture_stdout(true)
}

/// Execute the code and return stdout.
pub fn execute(code: &str) -> anyhow::Result<String> {
    let mut interpreter = init().build();
    interpreter.execute_str(Some("main.rs".into()), code)?;
    Ok(str::from_utf8(interpreter.stdout())?.into())
}

pub fn execute_expecting_error(code: &str) -> String {
    match execute(code) {
        Ok(stdout) => panic!(
            "expected failure, but execute was successful\n\
            ----------\n\
            code:\n{code}\n\n\
            ----------\n\
            stdout:\n{stdout}"
        ),
        Err(err) => suppress_color(|| err.to_string()),
    }
}

pub fn execute_file(path: &str) -> anyhow::Result<String> {
    let mut interpreter = init().build();
    let absolute_path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/integration")
        .join(path);
    interpreter.execute_file(absolute_path)?;
    Ok(str::from_utf8(interpreter.stdout())?.into())
}

pub fn execute_tests_from_file(path: &str) -> anyhow::Result<String> {
    let mut interpreter = init().run_tests(true).build();
    let absolute_path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/integration")
        .join(path);
    interpreter.execute_file(absolute_path)?;
    Ok(str::from_utf8(interpreter.stdout())?.into())
}
