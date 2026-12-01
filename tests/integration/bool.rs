use crate::{
    assert_error,
    runner::{Batch, assert_output},
    rustc::Expect,
};

fn binary_op_program(arg1: &str, op: &str, arg2: &str) -> String {
    format!(
        r#"
        fn main() {{
            let a = {arg1};
            let b = {arg2};
            let c = a {op} b;
            println!("{{}}", c);
        }}
        "#
    )
}

/// The type of a literal used as an operand in these tests.
fn operand_type(arg: &str) -> &'static str {
    if arg.ends_with("_u32") { "u32" } else { "bool" }
}

#[track_caller]
fn assert_op_unsupported(batch: &mut Batch, arg1: &str, op: &str, arg2: &str) {
    println!("checking that `{arg1} {op} {arg2}` fails");
    let (left, right) = (operand_type(arg1), operand_type(arg2));
    let rustc_error = match op {
        "+" => format!("cannot add `{right}` to `{left}`"),
        "-" => format!("cannot subtract `{right}` from `{left}`"),
        "*" => format!("cannot multiply `{left}` by `{right}`"),
        "/" => format!("cannot divide `{left}` by `{right}`"),
        "%" => format!("cannot calculate the remainder of `{left}` divided by `{right}`"),
        "&&" => "mismatched types".to_owned(),
        _ => format!("no implementation for `{left} {op} {right}`"),
    };
    let msg = batch.execute_expecting_error(
        &binary_op_program(arg1, op, arg2),
        Expect::compile_error(&[&rustc_error]),
    );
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
    let mut batch = Batch::new();
    for op in ["|", "&", "^"] {
        for arg1 in [true, false] {
            for arg2 in [true, false] {
                let stdout =
                    batch.execute(&binary_op_program(&arg1.to_string(), op, &arg2.to_string()));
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
    batch.finish();
}

#[test]
fn unsupported_operations_for_booleans() {
    let mut batch = Batch::new();
    for op in ["+", "-", "*", "/", "%", ">>", "<<"] {
        assert_op_unsupported(&mut batch, "true", op, "false");
    }
    batch.finish();
}

#[test]
fn unsupported_operations_with_bool_and_u32() {
    let mut batch = Batch::new();
    for op in ["+", "-", "*", "/", "%", ">>", "<<", "&", "|", "^", "&&"] {
        assert_op_unsupported(&mut batch, "true", op, "1_u32");
    }
    batch.finish();
}

#[test]
fn boolean_eq_method() {
    assert_output(
        r#"
        fn main() {
            let a = true;
            let b = true;
            assert_eq!(a.eq(&b), true);
            println!("{}", 1);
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
        rustc: { compile: ok, run: fail },
        @"
    Error: panicked: assertion `left == right` failed
      left: false
     right: true
       ╭─[ main.rs:4:5 ]
       │
     4 │     assert_eq!(a.eq(&b), true);
       │     ────┬────
       │         ╰────── panicked here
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
        rustc: [
            "mismatched types",
            "expected `&bool`, found `bool`",
        ],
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
            println!("{}", !a);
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
            println!("{{}}", a);
        }}
        "#
    )
}

#[test]
fn boolean_compound_assignment() {
    let mut batch = Batch::new();
    for op in ["|=", "&=", "^="] {
        for arg1 in [true, false] {
            for arg2 in [true, false] {
                let stdout = batch.execute(&compound_assign_program(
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
    batch.finish();
}

#[test]
fn unsupported_compound_assignments_for_booleans() {
    let mut batch = Batch::new();
    for op in ["+=", "-=", "*=", "/=", "%=", ">>=", "<<="] {
        let msg = batch.execute_expecting_error(
            &compound_assign_program("true", op, "false"),
            Expect::compile_error(&[&format!(
                "binary assignment operation `{op}` cannot be applied to type `bool`"
            )]),
        );
        assert!(
            msg.contains("is not implemented for"),
            "operation `{op}` for bools should be unsupported; actual error: {msg}"
        );
    }
    batch.finish();
}
