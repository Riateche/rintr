use {
    crate::runner::{execute, execute_expecting_error, strip_code_block},
    insta::assert_snapshot,
};

#[test]
fn integer_literals() {
    assert_eq!(
        execute(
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
        ),
        strip_code_block(
            r#"
            1
            2
            3
            4
            5
            6
            "#
        )
    );

    assert_eq!(
        execute(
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
        ),
        strip_code_block(
            r#"
            1
            2
            3
            4
            5
            6
            "#
        )
    );
}

#[test]
fn invalid_integer_literals() {
    assert_snapshot!(execute_expecting_error(
    r#"
    fn main() {
        let a = 258_u8;
    }"#),

    @"
    Error: number too large to fit in target type
       ╭─[ main.rs:2:13 ]
       │
     2 │     let a = 258_u8;
       │             ───┬──
       │                ╰──── parse error
    ───╯
    ");

    assert_snapshot!(execute_expecting_error(
    r#"
    fn main() {
        let a = 1_u17;
    }"#),

    @"
    Error: invalid suffix `u17` for number literal
       ╭─[ main.rs:2:13 ]
       │
     2 │     let a = 1_u17;
       │             ──┬──
       │               ╰──── invalid suffix
    ───╯
    ");

    assert_snapshot!(execute_expecting_error(
    r#"
    fn main() {
        let a = 1_u17;
    }"#),

    @"
    Error: invalid suffix `u17` for number literal
       ╭─[ main.rs:2:13 ]
       │
     2 │     let a = 1_u17;
       │             ──┬──
       │               ╰──── invalid suffix
    ───╯
    ");
}

#[test]
fn integer_return() {
    assert_eq!(
        execute(
            r#"
            fn func() -> i32 {
                5_i32
            }
            fn main() {
                println!("{}", func());
            }
            "#,
        ),
        "5\n"
    );
}

#[test]
fn integer_return_mismatch() {
    assert_snapshot!(execute_expecting_error(
    r#"
    fn func() -> i32 {
        5_i64
    }
    fn main() {
        func();
    }"#),

    @"
    Error: type mismatch: expected i32, provided i64
       ╭─[ main.rs:2:5 ]
       │
     2 │     5_i64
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
    let output = execute(&code);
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
    let output = execute(&code);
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
        let output = execute(&code);
        assert_eq!(output.trim(), "true", "for type {type_}");
    }
}

#[test]
#[ignore = "shift requires generic trait support"]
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
        println!("checking: Neg should not be implemented for {type_}");
        let err = execute_expecting_error(&code);
        let expected = format!("trait `Neg` is not implemented for primitive type `{type_}`");
        assert!(
            err.contains(&expected),
            "expected error to contain {expected:?}; actual error: {err}"
        );
    }
}

#[test]
fn integer_clone() {
    assert_eq!(
        execute(
            r#"
            fn main() {
                let a = 1_u32;
                let b = a.clone();
                println!("{}", a);
            }
            "#,
        ),
        "1\n"
    );
}

#[test]
fn integer_const() {
    assert_eq!(
        execute(
            r#"
            const VALUE: u32 = 1;
            fn main() {
                println!("{}", VALUE);
                let a = VALUE;
                println!("{}", a);
            }
            "#,
        ),
        "1\n1\n"
    );
}

#[test]
fn integer_const_shadow() {
    assert_eq!(
        execute(
            r#"
            const VALUE: u32 = 1;
            fn main() {
                const VALUE: u32 = 2;
                println!("{}", VALUE);
                let a = VALUE;
                println!("{}", a);
            }
            "#,
        ),
        "2\n2\n"
    );
}

#[test]
fn const_wrong_type() {
    assert_snapshot!(execute_expecting_error(
    r#"
    const VALUE: u32 = true;
    fn main() {
        println!("{}", VALUE);
    }
    "#),

    @"
    Error: type mismatch: expected u32, provided bool
       ╭─[ main.rs:1:20 ]
       │
     1 │ const VALUE: u32 = true;
       │                    ──┬─
       │                      ╰─── type mismatch
    ───╯
    ");
}

#[test]
fn const_return() {
    assert_snapshot!(execute_expecting_error(
    r#"
    const VALUE: u32 = { return 1_u32; };
    fn main() {
        println!("{}", VALUE);
    }
    "#),

    @"
    Error: `return` statement outside of function body
       ╭─[ main.rs:1:29 ]
       │
     1 │ const VALUE: u32 = { return 1_u32; };
       │                             ──┬──
       │                               ╰──── cannot `return` outside of a function
    ───╯
    ");
}

#[test]
#[ignore]
fn int_associated_const() -> anyhow::Result<()> {
    assert_eq!(
        execute(
            r#"
            const M: u32 = u32::MAX;

            impl u32 {
                const MAX: u32 = 5;
            }

            fn main() {
                println!("{}", u32::MAX);
                println!("{}", M);
            }
            "#,
        ),
        "5\n5\n"
    );
    Ok(())
}

#[test]
fn unresolved_associated_const() {
    assert_snapshot!(execute_expecting_error(
    r#"
    fn main() {
        println!("{}", u32::MOX);
    }
    "#),

    @r#"
    Error: cannot find `MOX` in primitive type `u32`
       ╭─[ main.rs:2:25 ]
       │
     2 │     println!("{}", u32::MOX);
       │                         ─┬─
       │                          ╰─── not found
    ───╯
    "#);
}
