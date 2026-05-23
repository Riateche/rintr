use anyhow::bail;
use rintr::{Interpreter, suppress_color};

pub fn expect_output(source_code: &str) -> anyhow::Result<String> {
    let mut interpreter = Interpreter::new();
    interpreter.set_capture_stdout(true);
    interpreter.execute_str(None, source_code)?;
    let stdout = str::from_utf8(interpreter.stdout())?;
    Ok(stdout.to_string())
}

pub fn expect_error(source_code: &str) -> anyhow::Result<String> {
    let mut interpreter = Interpreter::new();
    interpreter.set_capture_stdout(true);
    let result = interpreter.execute_str(None, source_code);
    let Err(error) = result else {
        bail!("program should return an error")
    };
    Ok(suppress_color(|| error.to_string()))
}
