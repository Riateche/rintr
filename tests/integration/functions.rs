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
    let err = execute_expecting_error(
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
    )?;
    assert!(
        err.to_string().contains("method without receiver"),
        "actual error: {err}"
    );
    Ok(())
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
    let error = execute_expecting_error(
        r#"
fn main() {
    let foo = 42_u32;
    println!("{}", foo(10_u32));
}
"#,
    )?
    .to_string();
    assert!(
        error.contains("expected function, found u32"),
        "actual error: {error}"
    );
    Ok(())
}

#[test]
fn incorrect_number_of_function_parameters() -> anyhow::Result<()> {
    let error = execute_expecting_error(
        r#"
fn foo(a: u32, b: u32) -> u32 {
    a + b
}

fn main() {
    println!("{}", foo(10_u32));
}
"#,
    )?
    .to_string();
    assert!(
        error.contains("invalid number of arguments: expected 2, provided 1"),
        "actual error: {error}"
    );
    Ok(())
}

#[test]
#[ignore = "not implemented yet"]
fn incorrect_return_type_from_a_function() -> anyhow::Result<()> {
    let error = execute_expecting_error(
        r#"
fn foo(a: u32, b: u32) -> u32 {
    true
}

fn main() {
    println!("{}", foo(10_u32, 20_u32));
}
"#,
    )?
    .to_string();
    assert!(
        error.contains("invalid number of arguments: expected 2, provided 1"),
        "actual error: {error}"
    );
    Ok(())
}
