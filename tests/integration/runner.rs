use {
    itertools::Itertools,
    rintr::{Interpreter, InterpreterBuilder, suppress_color},
    std::path::Path,
};

pub fn init() -> InterpreterBuilder {
    rintr::tracing::init_for_test();
    Interpreter::builder().capture_stdout(true)
}

/// Execute the code and return stdout.
#[track_caller]
pub fn execute(code: &str) -> String {
    try_execute(code).expect("execution failed")
}

/// Remove empty line from start/end (if any) and remove indentation
/// (based on indentation of the first line).
pub fn strip_code_block(code: &str) -> String {
    let mut lines = code.split("\n").map(|s| s.to_owned()).collect_vec();
    // Remove first and last line, if empty.
    if lines.first().is_some_and(|line| line.is_empty()) {
        lines.remove(0);
    }
    if lines.last().is_some_and(|line| line.is_empty()) {
        lines.pop();
    }
    let indent = lines
        .first()
        .map_or(0, |line| line.chars().take_while(|c| *c == ' ').count());
    for line in &mut lines {
        if line.is_empty() {
            continue;
        }
        assert!(line[..indent].chars().all(|c| c == ' '));
        *line = line[indent..].to_owned();
    }

    // Try to remove empty last line again after removing indent.
    if lines.last().is_some_and(|line| line.is_empty()) {
        lines.pop();
    }

    let mut output = lines.join("\n");
    // Ensure "\n" after last line as well.
    output.push('\n');
    output
}

#[track_caller]
pub fn try_execute(code: &str) -> anyhow::Result<String> {
    let code = strip_code_block(code);
    let mut interpreter = init().build();
    let scope = interpreter.default_scope_path().clone();
    interpreter.load_source(&scope, Some("main.rs".into()), &code)?;
    interpreter.execute_entry_point()?;
    Ok(str::from_utf8(interpreter.stdout())?.into())
}

#[track_caller]
pub fn execute_expecting_no_output(code: &str) {
    let output = try_execute(code).expect("execution failed");
    assert!(
        output.is_empty(),
        "expected empty output, actual output:\n{output}"
    );
}

#[track_caller]
pub fn execute_expecting_error(code: &str) -> String {
    match try_execute(code) {
        Ok(stdout) => panic!(
            "expected failure, but execute was successful\n\
            ----------\n\
            code:\n{code}\n\n\
            ----------\n\
            stdout:\n{stdout}"
        ),
        Err(err) => {
            println!("err: {err:?}");
            suppress_color(|| err.to_string())
        }
    }
}

pub fn execute_file(path: impl AsRef<Path>) -> anyhow::Result<String> {
    let mut interpreter = init().build();
    let scope = interpreter.default_scope_path().clone();
    interpreter.load_source_file(&scope, path)?;
    interpreter.execute_entry_point()?;
    Ok(str::from_utf8(interpreter.stdout())?.into())
}

#[track_caller]
pub fn try_execute_tests(code: &str) -> anyhow::Result<String> {
    let code = strip_code_block(code);
    let mut interpreter = init().run_tests(true).build();
    let scope = interpreter.default_scope_path().clone();
    interpreter.load_source(&scope, Some("main.rs".into()), &code)?;
    interpreter.execute_entry_point()?;
    Ok(str::from_utf8(interpreter.stdout())?.into())
}

#[track_caller]
pub fn execute_tests_expecting_error(code: &str) -> String {
    match try_execute_tests(code) {
        Ok(stdout) => panic!(
            "expected failure, but execute was successful\n\
            ----------\n\
            code:\n{code}\n\n\
            ----------\n\
            stdout:\n{stdout}"
        ),
        Err(err) => {
            println!("err: {err:?}");
            suppress_color(|| err.to_string())
        }
    }
}

pub fn execute_tests_from_file(path: &str) -> anyhow::Result<String> {
    let mut interpreter = init().run_tests(true).build();
    let absolute_path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/integration")
        .join(path);
    let scope = interpreter.default_scope_path().clone();
    interpreter.load_source_file(&scope, absolute_path)?;
    interpreter.execute_entry_point()?;
    Ok(str::from_utf8(interpreter.stdout())?.into())
}
