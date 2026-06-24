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

#[test]
fn const_in_module() {
    assert_eq!(
        execute(
            r#"
            const A: u32 = 1;
            fn main() {
                println!("{}", A);
            }
            "#,
        ),
        "1\n"
    );
}

#[test]
fn const_assertions() {
    assert_eq!(
        execute(
            r#"
            const _: () = assert!(1 == 1);

            const _: () = assert!(2 == 2);

            fn main() {
            }
            "#,
        ),
        ""
    );
}

#[test]
fn const_assertion_fails() {
    assert_snapshot!(execute_expecting_error(
    r#"
    const A: () = assert!(1 == 2);
    fn main() {
        A;
    }
    "#),

    @"assertion failed");
}

#[test]
fn unnamed_const_forbidden_in_impl() {
    assert_snapshot!(execute_expecting_error(
    r#"
    struct S;
    impl S {
        const _: () = assert!(2 == 2);
    }

    fn main() {
    }
    "#),

    @"
    Error: `const` items in this context need a name
       ╭─[ main.rs:3:11 ]
       │
     3 │     const _: () = assert!(2 == 2);
       │           ┬
       │           ╰── `_` is not a valid name for this `const` item
    ───╯
    ");
}

#[test]
fn const_assertions_not_evaluated_in_impl() {
    assert_eq!(
        execute(
            r#"
            struct S;
            impl S {
                const A: () = assert!(1 == 2);
            }

            fn main() {
            }
            "#,
        ),
        ""
    );
}
