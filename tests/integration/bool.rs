use crate::runner::{execute, execute_expecting_error};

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
                let source = test_program(arg1.to_string(), op.to_string(), arg2.to_string());
                let stdout = execute(&source)?;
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
        let source = test_program("true".to_string(), op.to_string(), "false".to_string());
        let e = execute_expecting_error(&source)?;
        assert!(
            e.to_string().contains("no implementation for")
                || e.to_string().contains("unsupported binary operation"),
            "actual error: {e}"
        );
    }
    Ok(())
}

#[test]
fn unsupported_operations_with_bool_and_u32() -> anyhow::Result<()> {
    rintr::tracing::init_for_test();
    for op in [
        "+", "-", "*", "/", "%", ">>", "<<", "&", "|", "^", "&&", "||",
    ] {
        let source = test_program("true".to_string(), op.to_string(), "1_u32".to_string());
        let e = execute_expecting_error(&source)?;
        assert!(
            e.to_string().contains("no implementation for")
                || e.to_string().contains("unsupported binary operation"),
            "actual error: {e}"
        );
    }
    Ok(())
}

#[test]
fn boolean_eq_method() -> anyhow::Result<()> {
    rintr::tracing::init_for_test();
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
