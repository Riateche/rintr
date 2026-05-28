use {
    anyhow::bail,
    rintr::{Interpreter, suppress_color},
    std::path::Path,
};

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

pub fn execute_expecting_error(code: &str, expected_error: &str) -> anyhow::Result<()> {
    match execute(code) {
        Ok(stdout) => bail!(
            "expected failure, but execute was successful\n\
            ----------\n\
            code:\n{code}\n\n\
            ----------\n\
            stdout:\n{stdout}"
        ),
        Err(err) => {
            let actual_error = suppress_color(|| err.to_string());
            if actual_error != expected_error {
                bail!(
                    "error text mismatch\n\
                    ----------\n\
                    code:\n{code}\n\n\
                    ----------\n\
                    actual error:\n{actual_error}\n\n\
                    ----------\n\
                    expected error:\n{expected_error}"
                );
            }
            Ok(())
        }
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
