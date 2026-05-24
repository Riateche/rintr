use crate::runner::execute_file;

#[test]
fn test_plus() -> anyhow::Result<()> {
    let stdout = execute_file("../inputs/plus.rs")?;
    assert_eq!(stdout, "5\n");
    Ok(())
}
