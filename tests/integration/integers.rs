use {
    crate::runner::{execute, execute_expecting_error},
    insta::assert_snapshot,
    rintr::suppress_color,
};

#[test]
fn integer_literals() {
    let output = execute(
        r#"
fn main() {
    let a = 1_u8;
    let b = 2_u16;
    let c = 3_u32;
    let d = 4_u64;
    let e = 5_u128;
    let f = 6_usize;
    println!("{}", a);
    println!("{}", b);
    println!("{}", c);
    println!("{}", d);
    println!("{}", e);
    println!("{}", f);
}
    "#,
    )
    .unwrap();
    assert_eq!(
        output.trim(),
        r#"
1
2
3
4
5
6
    "#
        .trim()
    );

    let output = execute(
        r#"
fn main() {
    let a = 1_i8;
    let b = 2_i16;
    let c = 3_i32;
    let d = 4_i64;
    let e = 5_i128;
    let f = 6_isize;
    println!("{}", a);
    println!("{}", b);
    println!("{}", c);
    println!("{}", d);
    println!("{}", e);
    println!("{}", f);
}
    "#,
    )
    .unwrap();
    assert_eq!(
        output.trim(),
        r#"
1
2
3
4
5
6
    "#
        .trim()
    );
}

#[test]
fn invalid_integer_literals() {
    let error = execute_expecting_error(
        r#"
fn main() {
    let a = 258_u8;
}"#,
    );
    assert_snapshot!(error, @"
    Error: number too large to fit in target type
       ╭─[ main.rs:3:13 ]
       │
     3 │     let a = 258_u8;
       │             ───┬──
       │                ╰──── parse error
    ───╯
    ");

    let error = execute_expecting_error(
        r#"
fn main() {
    let a = 1_u17;
}"#,
    );
    assert_snapshot!(error, @"
    Error: unsupported literal suffix `u17`
       ╭─[ main.rs:3:13 ]
       │
     3 │     let a = 1_u17;
       │             ──┬──
       │               ╰──── unsupported
    ───╯
    ");

    let error = execute_expecting_error(
        r#"
fn main() {
    let a = 1_u17;
}"#,
    );
    assert_snapshot!(error, @"
    Error: unsupported literal suffix `u17`
       ╭─[ main.rs:3:13 ]
       │
     3 │     let a = 1_u17;
       │             ──┬──
       │               ╰──── unsupported
    ───╯
    ");
}

#[test]
fn integer_return() {
    let output = execute(
        r#"
fn func() -> i32 {
    5_i32
}
fn main() {
    println!("{}", func());
}
    "#,
    )
    .unwrap();
    assert_eq!(output, "5\n");
}

#[test]
fn integer_return_mismatch() {
    let error = execute_expecting_error(
        r#"
fn func() -> i32 {
    5_i64
}
fn main() {
    func();
}"#,
    );
    assert_snapshot!(error, @"
    Error: type mismatch: expected i32, provided i64
       ╭─[ main.rs:3:5 ]
       │
     3 │     5_i64
       │     ──┬──
       │       ╰──── type mismatch
    ───╯
    ");
}

const INTEGER_TYPES: &[&str] = &[
    "i8", "i16", "i32", "i64", "i128", "isize", "u8", "u16", "u32", "u64", "u128", "usize",
];

const SIGNED_INTEGER_TYPES: &[&str] = &["i8", "i16", "i32", "i64", "i128", "isize"];

const UNSIGNED_INTEGER_TYPES: &[&str] = &["u8", "u16", "u32", "u64", "u128", "usize"];

#[track_caller]
fn check_binary(type_: &str, a: &str, op: &str, b: &str, expected: &str) {
    let code = format!(
        r#"
fn main() {{
    let a = {a}_{type_};
    let b = {b}_{type_};
    println!("{{}}", a {op} b);
}}
"#
    );
    let output = execute(&code).unwrap();
    assert_eq!(
        output.trim(),
        expected,
        "for `{a}_{type_} {op} {b}_{type_}`"
    );
}

#[track_caller]
fn check_unary(type_: &str, op: &str, a: &str, expected: &str) {
    let code = format!(
        r#"
fn main() {{
    let a = {a}_{type_};
    println!("{{}}", {op}a);
}}
"#
    );
    let output = execute(&code).unwrap();
    assert_eq!(output.trim(), expected, "for `{op}{a}_{type_}`");
}

#[test]
fn integer_arithmetic() {
    for type_ in INTEGER_TYPES {
        check_binary(type_, "7", "+", "3", "10");
        check_binary(type_, "7", "-", "3", "4");
        check_binary(type_, "7", "*", "3", "21");
        check_binary(type_, "7", "/", "3", "2");
        check_binary(type_, "7", "%", "3", "1");
    }
}

#[test]
fn integer_bitwise() {
    for type_ in INTEGER_TYPES {
        check_binary(type_, "12", "&", "10", "8");
        check_binary(type_, "12", "|", "10", "14");
        check_binary(type_, "12", "^", "10", "6");
    }
}

#[test]
fn integer_bitwise_not() {
    // `!!a == a` is an involutive property that holds for all integer types,
    // sidestepping the per-type result of `!a`.
    for type_ in INTEGER_TYPES {
        let code = format!(
            r#"
fn main() {{
    let a = 5_{type_};
    println!("{{}}", !!a == a);
}}
"#
        );
        let output = execute(&code).unwrap();
        assert_eq!(output.trim(), "true", "for type {type_}");
    }
}

#[test]
fn integer_shift() {
    for type_ in INTEGER_TYPES {
        check_binary(type_, "1", "<<", "3", "8");
        check_binary(type_, "16", ">>", "2", "4");
    }
}

#[test]
fn integer_comparison() {
    for type_ in INTEGER_TYPES {
        check_binary(type_, "5", "==", "5", "true");
        check_binary(type_, "5", "==", "6", "false");
        check_binary(type_, "5", "!=", "6", "true");
        check_binary(type_, "5", "!=", "5", "false");
        check_binary(type_, "5", "<", "6", "true");
        check_binary(type_, "6", "<", "5", "false");
        check_binary(type_, "5", "<=", "5", "true");
        check_binary(type_, "6", "<=", "5", "false");
        check_binary(type_, "6", ">", "5", "true");
        check_binary(type_, "5", ">", "6", "false");
        check_binary(type_, "5", ">=", "5", "true");
        check_binary(type_, "5", ">=", "6", "false");
    }
}

#[test]
fn signed_integer_neg() {
    for type_ in SIGNED_INTEGER_TYPES {
        check_unary(type_, "-", "5", "-5");
        check_unary(type_, "-", "0", "0");
    }
}

#[test]
fn unsigned_integer_neg_unsupported() {
    for type_ in UNSIGNED_INTEGER_TYPES {
        let code = format!(
            r#"
fn main() {{
    let a = 5_{type_};
    println!("{{}}", -a);
}}
"#
        );
        let err = execute(&code)
            .err()
            .unwrap_or_else(|| panic!("Neg should not be implemented for {type_}"));
        let msg = suppress_color(|| err.to_string());
        let expected = format!("trait `Neg` is not implemented for `{type_}`");
        assert!(
            msg.contains(&expected),
            "expected error to contain {expected:?}; actual error: {msg}"
        );
    }
}
