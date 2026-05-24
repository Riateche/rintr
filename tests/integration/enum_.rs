use rintr::Interpreter;

#[test]
fn enum_print() -> anyhow::Result<()> {
    rintr::tracing::init_for_test();
    let mut interpreter = Interpreter::new();
    interpreter.set_capture_stdout(true);
    interpreter.execute_str(
        None,
        r#"
enum Operator {
    Add,
    Subtract,
}

fn main() {
    let operator = Operator::Add;
    println!("{}", operator);
}
"#,
    )?;
    let stdout = str::from_utf8(interpreter.stdout())?;
    assert_eq!(stdout, "Add\n");
    Ok(())
}

#[test]
fn enum_pattern_matching() -> anyhow::Result<()> {
    rintr::tracing::init_for_test();
    let mut interpreter = Interpreter::new();
    interpreter.set_capture_stdout(true);
    interpreter.execute_str(
        None,
        r#"
enum Operator {
    Add,
    Subtract,
}

fn main() {
    let operator = Operator::Add;
    let one = 1_u32;
    let two = 2_u32;

    // Picking the right branch?
    match operator {
        Operator::Subtract => println!("{}", two),
        Operator::Add => println!("{}", one),
    }

    match operator {
        _ => println!("{}", two),
        Operator::Subtract => println!("{}", one),
    }
}
"#,
    )?;
    let stdout = str::from_utf8(interpreter.stdout())?;
    assert_eq!(stdout, "1\n2\n");
    Ok(())
}
