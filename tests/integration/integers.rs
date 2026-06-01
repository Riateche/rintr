use {
    crate::runner::{execute, execute_expecting_error},
    insta::assert_snapshot,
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
#[ignore]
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
    assert_snapshot!(error, @"");
}
