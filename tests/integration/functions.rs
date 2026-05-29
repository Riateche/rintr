use {
    crate::runner::{execute, execute_expecting_error},
    insta::assert_snapshot,
};

#[test]
fn normal_method_call() -> anyhow::Result<()> {
    let stdout = execute(
        r#"
impl u32 {
    fn foo(self, a: u32) -> u32 {
        self + 3_u32 + a
    }
}

fn main() {
    println!("{}", 1_u32.foo(2_u32));
}
"#,
    )?;
    assert_eq!(stdout, "6\n");
    Ok(())
}

#[test]
fn method_call_without_receiver() {
    let error = execute_expecting_error(
        r#"
impl u32 {
    fn foo(a: u32) -> u32 {
        self + 3_u32 + a
    }
}

fn main() {
    println!("{}", 1_u32.foo(2_u32));
}
"#,
    );
    assert_snapshot!(error, @r#"
    Error: unsupported method without receiver
       ╭─[ main.rs:3:5 ]
       │
     3 │ ╭─▶     fn foo(a: u32) -> u32 {
       ┆ ┆
     5 │ ├─▶     }
       │ │
       │ ╰─────────── unsupported
    ───╯
    "#);
}

#[test]
fn not_enough_arguments() {
    let error = execute_expecting_error(
        r#"
impl u32 {
    fn foo(self, a: u32) -> u32 {
        self + 3_u32 + a
    }
}

fn main() {
    println!("{}", 1_u32.foo());
}
"#,
    );
    assert_snapshot!(error, @r#"
    Error: invalid number of arguments: expected 1, provided 0
       ╭─[ main.rs:9:20 ]
       │
     9 │     println!("{}", 1_u32.foo());
       │                    ─────┬─────
       │                         ╰─────── invalid number of arguments
    ───╯
    "#);
}

#[test]
fn function_call() -> anyhow::Result<()> {
    let stdout = execute(
        r#"
fn alu(a: u32, b: u32, sel: bool) -> u32 {
    if sel {
        a + b
    } else {
        a - b
    }
}

fn main() {
    println!("{}", alu(10_u32, 5_u32, true));
    println!("{}", alu(10_u32, 5_u32, false));
}
"#,
    )?;
    assert_eq!(stdout, "15\n5\n");
    Ok(())
}

#[test]
fn expected_function() {
    let error = execute_expecting_error(
        r#"
fn main() {
    let foo = 42_u32;
    println!("{}", foo(10_u32));
}
"#,
    );
    assert_snapshot!(error, @r#"
Error: expected function, found u32
   ╭─[ main.rs:4:20 ]
   │
 4 │     println!("{}", foo(10_u32));
   │                    ─┬─
   │                     ╰─── not a function
───╯
"#,
    );
}

#[test]
fn incorrect_number_of_function_parameters() {
    let error = execute_expecting_error(
        r#"
fn foo(a: u32, b: u32) -> u32 {
    a + b
}

fn main() {
    println!("{}", foo(10_u32));
}
"#,
    );
    assert_snapshot!(error, @r#"
Error: invalid number of arguments: expected 2, provided 1
   ╭─[ main.rs:7:20 ]
   │
 7 │     println!("{}", foo(10_u32));
   │                    ─────┬─────
   │                         ╰─────── wrong number of arguments
───╯
"#,
    );
}

#[test]
fn missing_method() {
    let error = execute_expecting_error(
        r#"
enum X {
    A,
}

fn main() {
    let x = X::A;
    x.func();
}
"#,
    );
    assert_snapshot!(error, @"
    Error: no method `func` found for enum X in the current scope
       ╭─[ main.rs:8:7 ]
       │
     8 │     x.func();
       │       ──┬─
       │         ╰─── unresolved name
    ───╯
    ",
    );
}

#[test]
fn method_without_self() {
    let error = execute_expecting_error(
        r#"
enum X {
    A,
}

impl X {
    fn func() {}
}

fn main() {
    let x = X::A;
    x.func();
}
"#,
    );
    assert_snapshot!(error, @"
    Error: unsupported method without receiver
       ╭─[ main.rs:7:5 ]
       │
     7 │     fn func() {}
       │     ──────┬─────
       │           ╰─────── unsupported
    ───╯
    ",
    );
}

#[test]
fn incorrect_return_type_from_a_function() {
    let error = execute_expecting_error(
        r#"
fn foo(a: u32, b: u32) -> u32 {
    true
}

fn main() {
    println!("{}", foo(10_u32, 20_u32));
}
"#,
    );
    assert_snapshot!(error, @r#"
Error: type mismatch: expected u32, provided bool
   ╭─[ main.rs:3:5 ]
   │
 3 │     true
   │     ──┬─
   │       ╰─── type mismatch
───╯
"#,
    );
}
