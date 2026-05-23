use anyhow::bail;
use rintr::Interpreter;

fn test_program(arg1: String, op: String, arg2: String) -> String {
    format!(
        r#"
fn main() {{
    let a = {arg1};
    let b = {arg2};
    let c = a {op} b;
    println!("{{}}", c);
}}"#
    )
}

#[test]
fn boolean_operations() -> anyhow::Result<()> {
    rintr::tracing::init_for_test();
    for op in ["|", "&", "^"] {
        for arg1 in [true, false] {
            for arg2 in [true, false] {
                let mut interpreter = Interpreter::new();
                interpreter.set_capture_stdout(true);
                let source = test_program(arg1.to_string(), op.to_string(), arg2.to_string());
                interpreter.execute_str(None, &source)?;
                let stdout = str::from_utf8(interpreter.stdout())?;
                let expected = match op {
                    "|" => arg1 | arg2,
                    "&" => arg1 & arg2,
                    "^" => arg1 ^ arg2,
                    _ => unreachable!(),
                };
                assert_eq!(stdout, expected.to_string() + "\n");
            }
        }
    }
    Ok(())
}

#[test]
fn unsupported_operations_for_booleans() -> anyhow::Result<()> {
    rintr::tracing::init_for_test();
    for op in ["+", "-", "*", "/", "%", ">>", "<<"] {
        let mut interpreter = Interpreter::new();
        interpreter.set_capture_stdout(true);
        let source = test_program("true".to_string(), op.to_string(), "false".to_string());
        let result = interpreter.execute_str(None, &source);
        if let Err(e) = result {
            eprintln!("error: {}", e);
            assert!(
                e.to_string().contains("no implementation for")
                    || e.to_string().contains("unsupported binary operation")
            );
        } else {
            bail!("operation {op} should fail for booleans");
        }
    }
    Ok(())
}

#[test]
fn unsupported_operations_with_bool_and_u32() -> anyhow::Result<()> {
    rintr::tracing::init_for_test();
    for op in [
        "+", "-", "*", "/", "%", ">>", "<<", "&", "|", "^", "&&", "||",
    ] {
        let mut interpreter = Interpreter::new();
        interpreter.set_capture_stdout(true);
        let source = test_program("true".to_string(), op.to_string(), "1_u32".to_string());
        let result = interpreter.execute_str(None, &source);
        if let Err(e) = result {
            eprintln!("error: {}", e);
            assert!(
                e.to_string().contains("no implementation for")
                    || e.to_string().contains("unsupported binary operation")
            );
        } else {
            bail!("operation {op} should fail for bool and u32");
        }
    }
    Ok(())
}

#[test]
fn boolean_eq_method() -> anyhow::Result<()> {
    rintr::tracing::init_for_test();
    let mut interpreter = Interpreter::new();
    interpreter.set_capture_stdout(true);
    interpreter.execute_str(
        None,
        r#"
        fn main() {
            let a = true;
            let b = true;
            assert_eq!(a.eq(b), true);
        }
    "#,
    )?;

    let mut interpreter = Interpreter::new();
    interpreter.set_capture_stdout(true);
    let err = interpreter
        .execute_str(
            None,
            r#"
        fn main() {
            let a = true;
            let b = false;
            assert_eq!(a.eq(b), true);
        }
    "#,
        )
        .unwrap_err();
    assert!(
        err.to_string()
            .contains("assertion failed: `(left == right)`"),
        "actual error: {err}"
    );
    Ok(())
}
