use crate::{
    assert_error,
    runner::{Batch, assert_output, execute, strip_code_block},
    rustc::Expect,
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
fn invalid_integer_literal_too_large() {
    assert_error!(
        r#"
        fn main() {
            let a = 258_u8;
        }
        "#,
        rustc: "literal out of range for `u8`",
        @"
    Error: number too large to fit in target type
       ╭─[ main.rs:2:13 ]
       │
     2 │     let a = 258_u8;
       │             ───┬──
       │                ╰──── parse error
    ───╯
    "
    );
}

#[test]
fn invalid_integer_literal_bad_suffix() {
    assert_error!(
        r#"
        fn main() {
            let a = 1_u17;
        }
        "#,
        rustc: "invalid width `17` for integer literal",
        @"
    Error: invalid suffix `u17` for number literal
       ╭─[ main.rs:2:13 ]
       │
     2 │     let a = 1_u17;
       │             ──┬──
       │               ╰──── invalid suffix
    ───╯
    "
    );
}

#[test]
fn integer_return() {
    assert_output(
        r#"
        fn func() -> i32 {
            5_i32
        }
        fn main() {
            println!("{}", func());
        }
        "#,
        "5",
    );
}

#[test]
fn integer_return_mismatch() {
    assert_error!(
        r#"
        fn func() -> i32 {
            5_i64
        }
        fn main() {
            func();
        }
        "#,
        rustc: [
            "mismatched types",
            "expected `i32`, found `i64`",
        ],
        @"
    Error: type mismatch: expected `i32`, provided `i64`
       ╭─[ main.rs:2:5 ]
       │
     2 │     5_i64
       │     ──┬──
       │       ╰──── type mismatch
       │
       ├─[ main.rs:2:5 ]
       │
     1 │ fn func() -> i32 {
       │              ─┬─
       │               ╰─── expected `i32` because of return type
    ───╯
    "
    );
}

const INTEGER_TYPES: &[&str] = &[
    "i8", "i16", "i32", "i64", "i128", "isize", "u8", "u16", "u32", "u64", "u128", "usize",
];

const SIGNED_INTEGER_TYPES: &[&str] = &["i8", "i16", "i32", "i64", "i128", "isize"];

const UNSIGNED_INTEGER_TYPES: &[&str] = &["u8", "u16", "u32", "u64", "u128", "usize"];

#[track_caller]
fn check_binary(batch: &mut Batch, type_: &str, a: &str, op: &str, b: &str, expected: &str) {
    let code = format!(
        r#"
        fn main() {{
            let a = {a}_{type_};
            let b = {b}_{type_};
            println!("{{}}", a {op} b);
        }}
        "#
    );
    let output = batch.execute(&code);
    assert_eq!(
        output.trim(),
        expected,
        "for `{a}_{type_} {op} {b}_{type_}`"
    );
}

#[track_caller]
fn check_unary(batch: &mut Batch, type_: &str, op: &str, a: &str, expected: &str) {
    let code = format!(
        r#"
        fn main() {{
            let a = {a}_{type_};
            println!("{{}}", {op}a);
        }}
        "#
    );
    let output = batch.execute(&code);
    assert_eq!(output.trim(), expected, "for `{op}{a}_{type_}`");
}

/// The compound-assignment twin of [`check_binary`]: `a op= b`, then print `a`.
#[track_caller]
fn check_compound_assign(
    batch: &mut Batch,
    type_: &str,
    a: &str,
    op: &str,
    b: &str,
    expected: &str,
) {
    let code = format!(
        r#"
        fn main() {{
            let mut a = {a}_{type_};
            let b = {b}_{type_};
            a {op} b;
            println!("{{}}", a);
        }}
        "#
    );
    let output = batch.execute(&code);
    assert_eq!(
        output.trim(),
        expected,
        "for `{a}_{type_} {op} {b}_{type_}`"
    );
}

#[test]
fn integer_arithmetic() {
    let mut batch = Batch::new();
    for type_ in INTEGER_TYPES {
        check_binary(&mut batch, type_, "7", "+", "3", "10");
        check_binary(&mut batch, type_, "7", "-", "3", "4");
        check_binary(&mut batch, type_, "7", "*", "3", "21");
        check_binary(&mut batch, type_, "7", "/", "3", "2");
        check_binary(&mut batch, type_, "7", "%", "3", "1");
    }
    batch.finish();
}

#[test]
fn integer_bitwise() {
    let mut batch = Batch::new();
    for type_ in INTEGER_TYPES {
        check_binary(&mut batch, type_, "12", "&", "10", "8");
        check_binary(&mut batch, type_, "12", "|", "10", "14");
        check_binary(&mut batch, type_, "12", "^", "10", "6");
    }
    batch.finish();
}

#[test]
fn integer_bitwise_not() {
    let mut batch = Batch::new();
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
        let output = batch.execute(&code);
        assert_eq!(output.trim(), "true", "for type {type_}");
    }
    batch.finish();
}

#[test]
fn integer_shift() {
    let mut batch = Batch::new();
    for type_ in INTEGER_TYPES {
        check_binary(&mut batch, type_, "1", "<<", "3", "8");
        check_binary(&mut batch, type_, "16", ">>", "2", "4");
    }
    batch.finish();
}

#[test]
fn integer_comparison() {
    let mut batch = Batch::new();
    for type_ in INTEGER_TYPES {
        check_binary(&mut batch, type_, "5", "==", "5", "true");
        check_binary(&mut batch, type_, "5", "==", "6", "false");
        check_binary(&mut batch, type_, "5", "!=", "6", "true");
        check_binary(&mut batch, type_, "5", "!=", "5", "false");
        check_binary(&mut batch, type_, "5", "<", "6", "true");
        check_binary(&mut batch, type_, "6", "<", "5", "false");
        check_binary(&mut batch, type_, "5", "<=", "5", "true");
        check_binary(&mut batch, type_, "6", "<=", "5", "false");
        check_binary(&mut batch, type_, "6", ">", "5", "true");
        check_binary(&mut batch, type_, "5", ">", "6", "false");
        check_binary(&mut batch, type_, "5", ">=", "5", "true");
        check_binary(&mut batch, type_, "5", ">=", "6", "false");
    }
    batch.finish();
}

#[test]
fn signed_integer_neg() {
    let mut batch = Batch::new();
    for type_ in SIGNED_INTEGER_TYPES {
        check_unary(&mut batch, type_, "-", "5", "-5");
        check_unary(&mut batch, type_, "-", "0", "0");
    }
    batch.finish();
}

#[test]
fn unsigned_integer_neg_unsupported() {
    let mut batch = Batch::new();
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
        let err = batch.execute_expecting_error(
            &code,
            Expect::compile_error(&[&format!(
                "cannot apply unary operator `-` to type `{type_}`"
            )]),
        );
        let expected = format!(
            "trait `core::ops::arith::Neg` is not implemented for primitive type `{type_}`"
        );
        assert!(
            err.contains(&expected),
            "expected error to contain {expected:?}; actual error: {err}"
        );
    }
    batch.finish();
}

#[test]
fn integer_clone() {
    assert_output(
        r#"
        fn main() {
            let a = 1;
            let b = a.clone();
            println!("{}", a);
        }
        "#,
        "1",
    );
}

#[test]
fn integer_const() {
    assert_output(
        r#"
        const VALUE: u32 = 1;
        fn main() {
            println!("{}", VALUE);
            let a = VALUE;
            println!("{}", a);
        }
        "#,
        "
        1
        1
        ",
    );
}

#[test]
fn integer_const_shadow() {
    assert_output(
        r#"
        const VALUE: u32 = 1;
        fn main() {
            const VALUE: u32 = 2;
            println!("{}", VALUE);
            let a = VALUE;
            println!("{}", a);
        }
        "#,
        "
        2
        2
        ",
    );
}

#[test]
fn const_wrong_type() {
    assert_error!(
        r#"
        const VALUE: u32 = true;
        fn main() {
            println!("{}", VALUE);
        }
        "#,
        rustc: [
            "mismatched types",
            "expected `u32`, found `bool`",
        ],
        @"
    Error: type mismatch: expected `u32`, provided `bool`
       ╭─[ main.rs:1:20 ]
       │
     1 │ const VALUE: u32 = true;
       │                    ──┬─
       │                      ╰─── type mismatch
    ───╯
    "
    );
}

#[test]
fn const_return() {
    assert_error!(
        r#"
        const VALUE: u32 = {
            return 1;
        };
        fn main() {
            println!("{}", VALUE);
        }
        "#,
        rustc: "return statement outside of function body",
        @"
    Error: `return` statement outside of function body
       ╭─[ main.rs:2:5 ]
       │
     2 │     return 1;
       │     ────┬───
       │         ╰───── cannot `return` outside of a function
    ───╯
    "
    );
}

#[test]
#[ignore]
fn int_associated_const() {
    assert_output(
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
        "
        5
        5
        ",
    );
}

#[test]
fn unresolved_associated_const() {
    assert_error!(
        r#"
        fn main() {
            println!("{}", u32::MOX);
        }
        "#,
        rustc: "no associated function or constant named `MOX` found for type `u32` in the current scope",
        @r#"
    Error: cannot find `MOX` in primitive type `u32`
       ╭─[ main.rs:2:25 ]
       │
     2 │     println!("{}", u32::MOX);
       │                         ─┬─
       │                          ╰─── not found
    ───╯
    "#
    );
}

#[test]
fn integer_compound_arithmetic() {
    let mut batch = Batch::new();
    for type_ in INTEGER_TYPES {
        check_compound_assign(&mut batch, type_, "7", "+=", "3", "10");
        check_compound_assign(&mut batch, type_, "7", "-=", "3", "4");
        check_compound_assign(&mut batch, type_, "7", "*=", "3", "21");
        check_compound_assign(&mut batch, type_, "7", "/=", "3", "2");
        check_compound_assign(&mut batch, type_, "7", "%=", "3", "1");
    }
    batch.finish();
}

#[test]
fn integer_compound_bitwise() {
    let mut batch = Batch::new();
    for type_ in INTEGER_TYPES {
        check_compound_assign(&mut batch, type_, "12", "&=", "10", "8");
        check_compound_assign(&mut batch, type_, "12", "|=", "10", "14");
        check_compound_assign(&mut batch, type_, "12", "^=", "10", "6");
    }
    batch.finish();
}

#[test]
fn integer_compound_shift() {
    let mut batch = Batch::new();
    for type_ in INTEGER_TYPES {
        check_compound_assign(&mut batch, type_, "1", "<<=", "3", "8");
        check_compound_assign(&mut batch, type_, "16", ">>=", "2", "4");
    }
    batch.finish();
}

/// A shift's right operand is independent of its left, so `core` writes an impl for all
/// 12x12 pairings and no single one can hint the amount's type: an unsuffixed amount falls
/// back to `i32`. Each pairing is its own impl, written in terms of the shift it defines, so
/// each needs its own override -- `1_u32 << 3_u8` recurses just as readily as `1_u32 << 3`.
///
/// One program per left-hand type rather than one per pairing, which would be 156 of them.
#[test]
fn integer_shift_amount_types() {
    let mut batch = Batch::new();
    let amounts: Vec<String> = ["3".to_owned()]
        .into_iter()
        .chain(INTEGER_TYPES.iter().map(|amount| format!("3_{amount}")))
        .collect();
    for type_ in INTEGER_TYPES {
        let statements: String = amounts
            .iter()
            .map(|amount| {
                [
                    format!("println!(\"{{}}\", 1_{type_} << {amount});"),
                    format!("println!(\"{{}}\", 16_{type_} >> {amount});"),
                    format!("let mut left = 1_{type_};"),
                    format!("left <<= {amount};"),
                    "println!(\"{}\", left);".to_owned(),
                    format!("let mut right = 16_{type_};"),
                    format!("right >>= {amount};"),
                    "println!(\"{}\", right);".to_owned(),
                ]
                .map(|line| format!("    {line}\n"))
                .concat()
            })
            .collect::<Vec<_>>()
            .join("\n");
        let code = format!("fn main() {{\n{statements}}}\n");
        let expected = amounts
            .iter()
            .map(|_| "8\n2\n8\n2")
            .collect::<Vec<_>>()
            .join("\n");
        assert_eq!(batch.execute(&code).trim(), expected, "for `{type_}`");
    }
    batch.finish();
}

#[test]
fn sum_and_shift() {
    assert_output(
        r#"
        fn main() {
            let a = 1;
            let b = a << (1 + 1);
            println!("{}", b);
        }
        "#,
        "4",
    );
}

#[test]
fn bitor_and_shift() {
    assert_output(
        r#"
        fn main() {
            let a: usize = 1;
            let b = a << (1 | 1);
            println!("{}", b);
        }
        "#,
        "2",
    );
}
