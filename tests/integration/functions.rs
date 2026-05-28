use crate::runner::{execute, execute_expecting_error};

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
fn method_call_without_receiver() -> anyhow::Result<()> {
    execute_expecting_error(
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
        r#"Error: unsupported method without receiver
   ╭─[ main.rs:3:5 ]
   │
 3 │ ╭─▶     fn foo(a: u32) -> u32 {
   ┆ ┆
 5 │ ├─▶     }
   │ │
   │ ╰─────────── unsupported
───╯
"#,
    )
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
fn expected_function() -> anyhow::Result<()> {
    execute_expecting_error(
        r#"
fn main() {
    let foo = 42_u32;
    println!("{}", foo(10_u32));
}
"#,
        r#"Error: expected function, found u32
   ╭─[ main.rs:4:20 ]
   │
 4 │     println!("{}", foo(10_u32));
   │                    ─┬─
   │                     ╰─── not a function
───╯
"#,
    )
}

#[test]
fn incorrect_number_of_function_parameters() -> anyhow::Result<()> {
    execute_expecting_error(
        r#"
fn foo(a: u32, b: u32) -> u32 {
    a + b
}

fn main() {
    println!("{}", foo(10_u32));
}
"#,
        r#"Error: invalid number of arguments: expected 2, provided 1
   ╭─[ main.rs:7:20 ]
   │
 7 │     println!("{}", foo(10_u32));
   │                    ─────┬─────
   │                         ╰─────── wrong number of arguments
───╯
"#,
    )
}
