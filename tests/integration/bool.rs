use crate::{
    assert_error,
    runner::{assert_output, execute, execute_expecting_error},
};

fn binary_op_program(arg1: &str, op: &str, arg2: &str) -> String {
    format!(
        r#"
        fn main() {{
            let a = {arg1};
            let b = {arg2};
            let c = a {op} b;
            println_old!("{{}}", c);
        }}
        "#
    )
}

#[track_caller]
fn assert_op_unsupported(arg1: &str, op: &str, arg2: &str) {
    println!("checking that `{arg1} {op} {arg2}` fails");
    let msg = execute_expecting_error(&binary_op_program(arg1, op, arg2));
    let expected = &[
        "is not implemented for",
        "unsupported logical operator",
        "type mismatch: expected `bool`, provided `u32`",
    ];
    if !expected.iter().any(|expected| msg.contains(expected)) {
        panic!("operation `{op}` for {arg1}/{arg2} should be unsupported; actual error: {msg}");
    }
}

#[test]
fn boolean_operations() {
    for op in ["|", "&", "^"] {
        for arg1 in [true, false] {
            for arg2 in [true, false] {
                let stdout = execute(&binary_op_program(&arg1.to_string(), op, &arg2.to_string()));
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
}

#[test]
fn unsupported_operations_for_booleans() {
    for op in ["+", "-", "*", "/", "%", ">>", "<<"] {
        assert_op_unsupported("true", op, "false");
    }
}

#[test]
fn unsupported_operations_with_bool_and_u32() {
    for op in ["+", "-", "*", "/", "%", ">>", "<<", "&", "|", "^", "&&"] {
        assert_op_unsupported("true", op, "1_u32");
    }
}

#[test]
fn boolean_eq_method() {
    assert_output(
        r#"
        fn main() {
            let a = true;
            let b = true;
            assert_eq!(a.eq(&b), true);
            println_old!("{}", 1);
        }
        "#,
        "1",
    );
}

#[test]
fn boolean_eq_method_assertion_fails() {
    assert_error!(
        r#"
        fn main() {
            let a = true;
            let b = false;
            assert_eq!(a.eq(&b), true);
        }
        "#,
        @"
    Error: assertion failed: `(left == right)`
      left: `false`
     right: `true`
       ╭─[ main.rs:4:5 ]
       │
     4 │     assert_eq!(a.eq(&b), true);
       │     ─────────────┬────────────
       │                  ╰────────────── assertion failed
    ───╯
    "
    );
}

#[test]
fn boolean_eq_method_type_mismatch() {
    assert_error!(
        r#"
        fn main() {
            let a = true;
            let b = false;
            assert_eq!(a.eq(b), true);
        }
        "#,
        @"
    Error: type mismatch: expected `&bool`, provided `bool`
       ╭─[ main.rs:4:21 ]
       │
     4 │     assert_eq!(a.eq(b), true);
       │                     ┬
       │                     ╰── type mismatch
    ───╯
    "
    );
}

#[test]
fn bool_negate() {
    assert_output(
        r#"
        fn main() {
            let a = false;
            println_old!("{}", !a);
        }
        "#,
        "true",
    );
}

fn compound_assign_program(arg1: &str, op: &str, arg2: &str) -> String {
    format!(
        r#"
        fn main() {{
            let mut a = {arg1};
            let b = {arg2};
            a {op} b;
            println_old!("{{}}", a);
        }}
        "#
    )
}

#[test]
fn boolean_compound_assignment() {
    for op in ["|=", "&=", "^="] {
        for arg1 in [true, false] {
            for arg2 in [true, false] {
                let stdout = execute(&compound_assign_program(
                    &arg1.to_string(),
                    op,
                    &arg2.to_string(),
                ));
                let expected = match op {
                    "|=" => arg1 | arg2,
                    "&=" => arg1 & arg2,
                    "^=" => arg1 ^ arg2,
                    _ => unreachable!(),
                };
                assert_eq!(stdout, expected.to_string() + "\n");
            }
        }
    }
}

#[test]
fn unsupported_compound_assignments_for_booleans() {
    for op in ["+=", "-=", "*=", "/=", "%=", ">>=", "<<="] {
        let msg = execute_expecting_error(&compound_assign_program("true", op, "false"));
        assert!(
            msg.contains("is not implemented for"),
            "operation `{op}` for bools should be unsupported; actual error: {msg}"
        );
    }
}
