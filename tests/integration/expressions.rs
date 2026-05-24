use {
    crate::runner::{execute, execute_expecting_error},
    rintr::Interpreter,
};

#[test]
fn if_expression() -> anyhow::Result<()> {
    let output = execute(
        r#"
    fn main() {
        let a = true;
        let r = if a {
            1_u32
        } else {
            2_u32
        };
        println!("{}", r);
    }
    "#,
    )?;
    assert_eq!(output, "1\n");

    let output = execute(
        r#"
    fn main() {
        let a = false;
        let r = if a {
            1_u32
        } else {
            2_u32
        };
        println!("{}", r);
    }
    "#,
    )?;
    assert_eq!(output, "2\n");

    let error = execute_expecting_error(
        r#"
fn main() {
    let a = 2_u32;
    let r = if a {
        1_u32
    } else {
        2_u32
    };
    println!("{}", r);
}
"#,
    )?;
    assert!(
        error
            .to_string()
            .contains("type mismatch: expected bool, provided u32"),
        "actual error: {error}"
    );

    let error = execute_expecting_error(
        r#"
fn main() {
    let a = true;
    let r = if a {
        1_u32
    };
    println!("{}", r);
}
"#,
    )?;
    assert!(
        error
            .to_string()
            .contains("type mismatch: expected unit, provided u32"),
        "actual error: {error}"
    );

    let output = execute(
        r#"
fn main() {
    let a = false;
    let b = false;
    let r = if a {
        1_u32
    } else if b {
        2_u32
    } else {
        3_u32
    };
    println!("{}", r);
}
"#,
    )?;
    assert_eq!(output, "3\n");
    Ok(())
}

#[test]
#[should_panic]
fn addition_with_overflow_checks() {
    let mut interpreter = Interpreter::new();
    interpreter.set_overflow_checks(true);
    let _ = interpreter.execute_str(
        None,
        r#"
fn main() {
    let a = 0xFFFFFFFF_u32;
    let b = 1_u32;
    let c = a + b;
    println!("{}", c);
}"#,
    );
}

#[test]
fn addition_without_overflow_checks() {
    let mut interpreter = Interpreter::new();
    interpreter.set_overflow_checks(false);
    interpreter.set_capture_stdout(true);
    interpreter
        .execute_str(
            None,
            r#"
fn main() {
    let a = 0xFFFFFFFF_u32;
    let b = 1_u32;
    let c = a + b;
    println!("{}", c);
}"#,
        )
        .expect("execution should succeed");
    let stdout = str::from_utf8(interpreter.stdout()).expect("stdout should be valid UTF-8");
    assert_eq!(stdout, "0\n");
}

#[test]
#[should_panic]
fn subtraction_with_overflow_checks() {
    let mut interpreter = Interpreter::new();
    interpreter.set_overflow_checks(true);
    let _ = interpreter.execute_str(
        None,
        r#"
fn main() {
    let a = 0_u32;
    let b = 1_u32;
    let c = a - b;
    println!("{}", c);
}"#,
    );
}

#[test]
fn subtraction_without_overflow_checks() {
    let mut interpreter = Interpreter::new();
    interpreter.set_overflow_checks(false);
    interpreter.set_capture_stdout(true);
    interpreter
        .execute_str(
            None,
            r#"
fn main() {
    let a = 0_u32;
    let b = 1_u32;
    let c = a - b;
    println!("{}", c);
}"#,
        )
        .expect("execution should succeed");
    let stdout = str::from_utf8(interpreter.stdout()).expect("stdout should be valid UTF-8");
    assert_eq!(stdout, "4294967295\n"); // 2^32 - 1
}
