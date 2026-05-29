use {
    crate::runner::{execute, execute_expecting_error},
    insta::assert_snapshot,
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
    );
    assert_snapshot!(error, @r#"
    Error: type mismatch: expected bool, provided u32
       ╭─[ main.rs:4:16 ]
       │
     4 │     let r = if a {
       │                ┬
       │                ╰── type mismatch
    ───╯
    "#);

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
    );
    assert_snapshot!(error, @r#"
    Error: type mismatch: expected unit, provided u32
       ╭─[ main.rs:4:18 ]
       │
     4 │ ╭─▶     let r = if a {
       ┆ ┆
     6 │ ├─▶     };
       │ │
       │ ╰──────────── type mismatch
    ───╯
    "#);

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

const OVERFLOW_ADD: &str = r#"
fn main() {
    let a = 0xFFFFFFFF_u32;
    let b = 1_u32;
    let c = a + b;
    println!("{}", c);
}"#;

const OVERFLOW_SUB: &str = r#"
fn main() {
    let a = 0_u32;
    let b = 1_u32;
    let c = a - b;
    println!("{}", c);
}"#;

fn run_with_overflow_checks(code: &str, enabled: bool) -> anyhow::Result<String> {
    rintr::tracing::init_for_test();
    let mut interpreter = Interpreter::new();
    interpreter.set_overflow_checks(enabled);
    interpreter.set_capture_stdout(true);
    interpreter.execute_str(Some("main.rs".into()), code)?;
    Ok(str::from_utf8(interpreter.stdout())?.into())
}

#[test]
#[should_panic(expected = "attempt to add with overflow")]
fn addition_with_overflow_checks() {
    run_with_overflow_checks(OVERFLOW_ADD, true).unwrap();
}

#[test]
fn addition_without_overflow_checks() -> anyhow::Result<()> {
    let stdout = run_with_overflow_checks(OVERFLOW_ADD, false)?;
    assert_eq!(stdout, "0\n");
    Ok(())
}

#[test]
#[should_panic(expected = "attempt to subtract with overflow")]
fn subtraction_with_overflow_checks() {
    run_with_overflow_checks(OVERFLOW_SUB, true).unwrap();
}

#[test]
fn subtraction_without_overflow_checks() -> anyhow::Result<()> {
    let stdout = run_with_overflow_checks(OVERFLOW_SUB, false)?;
    assert_eq!(stdout, "4294967295\n"); // 2^32 - 1
    Ok(())
}
