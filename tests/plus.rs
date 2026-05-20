use rintr::Interpreter;

#[test]
fn test_plus() -> anyhow::Result<()> {
    let mut interpreter = Interpreter::new();
    interpreter.execute_file("./tests/inputs/plus.rs")?;
    Ok(())
}
