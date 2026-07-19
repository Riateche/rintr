use {
    crate::{
        assert_error,
        runner::{assert_output, execute_expecting_error, try_execute_common},
    },
    insta::assert_snapshot,
};

#[test]
fn if_expression() {
    assert_output(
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
        "1",
    );
}

#[test]
fn if_expression2() {
    assert_output(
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
        "2",
    );
}

#[test]
fn if_expression_condition_type_mismatch() {
    assert_error!(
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
        @"
    Error: type mismatch: expected bool, provided u32
       ╭─[ main.rs:3:16 ]
       │
     3 │     let r = if a {
       │                ┬
       │                ╰── type mismatch
    ───╯
    ");
}

#[test]
fn if_expression_disallows_non_unit_value_without_else() {
    assert_error!(
        r#"
        fn main() {
            let a = true;
            let r = if a {
                1_u32
            };
            println!("{}", r);
        }
        "#,
        @"
    Error: type mismatch: expected (), provided u32
       ╭─[ main.rs:4:9 ]
       │
     4 │         1_u32
       │         ──┬──
       │           ╰──── type mismatch
    ───╯
    ");
}

#[test]
fn if_else_if_else() {
    assert_output(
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
        "3",
    );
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

fn run_with_overflow_checks(code: &str, enabled: bool) -> String {
    try_execute_common("main.rs", code, enabled, false, true).unwrap()
}

#[test]
#[should_panic(expected = "attempt to add with overflow")]
fn addition_with_overflow_checks() {
    run_with_overflow_checks(OVERFLOW_ADD, true);
}

#[test]
fn addition_without_overflow_checks() {
    let stdout = run_with_overflow_checks(OVERFLOW_ADD, false);
    assert_eq!(stdout, "0\n");
}

#[test]
#[should_panic(expected = "attempt to subtract with overflow")]
fn subtraction_with_overflow_checks() {
    run_with_overflow_checks(OVERFLOW_SUB, true);
}

#[test]
fn subtraction_without_overflow_checks() {
    let stdout = run_with_overflow_checks(OVERFLOW_SUB, false);
    assert_eq!(stdout, "4294967295\n"); // 2^32 - 1
}

#[test]
fn const_in_module() {
    assert_output(
        r#"
        const A: u32 = 1;
        fn main() {
            println!("{}", A);
        }
        "#,
        "1",
    );
}

#[test]
fn const_assertions() {
    assert_output(
        r#"
        const _: () = assert!(1 == 1);

        const _: () = assert!(2 == 2);

        fn main() {
            println!("{}", 1);
        }
        "#,
        "1",
    );
}

#[test]
fn const_assertion_fails() {
    assert_error!(
        r#"
        const A: () = assert!(1 == 2);
        fn main() {
            A;
        }
        "#,
        @"assertion failed"
    );
}

#[test]
fn unnamed_const_forbidden_in_impl() {
    assert_error!(
        r#"
        struct S;
        impl S {
            const _: () = assert!(2 == 2);
        }

        fn main() {
        }
        "#,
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
    assert_output(
        r#"
        struct S;
        impl S {
            const A: () = assert!(1 == 2);
        }

        fn main() {
            println!("{}", 1);
        }
        "#,
        "1",
    );
}
