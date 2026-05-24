use crate::runner::{execute, execute_expecting_error};

fn binary_op_program(arg1: &str, op: &str, arg2: &str) -> String {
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

#[track_caller]
fn assert_op_unsupported(arg1: &str, op: &str, arg2: &str) -> anyhow::Result<()> {
    let err = execute_expecting_error(&binary_op_program(arg1, op, arg2))?;
    let msg = err.to_string();
    assert!(
        msg.contains("no implementation for") || msg.contains("unsupported binary operation"),
        "operation `{op}` for {arg1}/{arg2} should be unsupported; actual error: {msg}"
    );
    Ok(())
}

#[test]
fn boolean_operations() -> anyhow::Result<()> {
    for op in ["|", "&", "^"] {
        for arg1 in [true, false] {
            for arg2 in [true, false] {
                let stdout = execute(&binary_op_program(&arg1.to_string(), op, &arg2.to_string()))?;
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
    for op in ["+", "-", "*", "/", "%", ">>", "<<"] {
        assert_op_unsupported("true", op, "false")?;
    }
    Ok(())
}

#[test]
fn unsupported_operations_with_bool_and_u32() -> anyhow::Result<()> {
    for op in [
        "+", "-", "*", "/", "%", ">>", "<<", "&", "|", "^", "&&", "||",
    ] {
        assert_op_unsupported("true", op, "1_u32")?;
    }
    Ok(())
}

#[test]
fn boolean_eq_method() -> anyhow::Result<()> {
    execute(
        r#"
        fn main() {
            let a = true;
            let b = true;
            assert_eq!(a.eq(b), true);
        }
    "#,
    )?;

    let err = execute_expecting_error(
        r#"
        fn main() {
            let a = true;
            let b = false;
            assert_eq!(a.eq(b), true);
        }
    "#,
    )?;
    assert!(
        err.to_string()
            .contains("assertion failed: `(left == right)`"),
        "actual error: {err}"
    );
    Ok(())
}
