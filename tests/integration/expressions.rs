use {
    crate::runner::{execute, execute_expecting_error, init},
    insta::assert_snapshot,
};

#[test]
fn if_expression() -> anyhow::Result<()> {
    assert_eq!(
        execute(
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
        ),
        "1\n"
    );

    assert_eq!(
        execute(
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
        ),
        "2\n"
    );

    assert_snapshot!(execute_expecting_error(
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
    "#),

    @"
    Error: type mismatch: expected bool, provided u32
       ╭─[ main.rs:3:16 ]
       │
     3 │     let r = if a {
       │                ┬
       │                ╰── type mismatch
    ───╯
    ");

    assert_snapshot!(execute_expecting_error(
    r#"
    fn main() {
        let a = true;
        let r = if a {
            1_u32
        };
        println!("{}", r);
    }
    "#),

    @"
    Error: type mismatch: expected (), provided u32
       ╭─[ main.rs:3:18 ]
       │
     3 │ ╭─▶     let r = if a {
       ┆ ┆
     5 │ ├─▶     };
       │ │
       │ ╰──────────── type mismatch
    ───╯
    ");

    assert_eq!(
        execute(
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
        ),
        "3\n"
    );
    Ok(())
}

const OVERFLOW_ADD: &str = r#"
    fn main() {
        let a = 0xFFFFFFFF_u32;
        let b = 1_u32;
        let c = a + b;
        println!("{}", c);
    }
    "#;

const OVERFLOW_SUB: &str = r#"
    fn main() {
        let a = 0_u32;
        let b = 1_u32;
        let c = a - b;
        println!("{}", c);
    }
    "#;

fn run_with_overflow_checks(code: &str, enabled: bool) -> anyhow::Result<String> {
    let mut interpreter = init().overflow_checks(enabled).build();
    let scope = interpreter.default_scope_path().clone();
    interpreter.load_source(&scope, Some("main.rs".into()), code)?;
    interpreter.execute_entry_point()?;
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
