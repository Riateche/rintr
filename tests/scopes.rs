use rintr::Interpreter;

#[test]
fn scopes() -> anyhow::Result<()> {
    rintr::tracing::init_for_test();
    let mut interpreter = Interpreter::new();
    interpreter.set_capture_stdout(true);
    interpreter.execute_str(
        None,
        r#"
fn main() {
    let a = 1_u32;
    println!("{}", a);
    {
        let a = 2_u32;
        println!("{}", a);
    }
    println!("{}", a);
}
    "#,
    )?;

    let stdout = str::from_utf8(interpreter.stdout())?;
    assert_eq!(stdout, "1\n2\n1\n");
    Ok(())
}
