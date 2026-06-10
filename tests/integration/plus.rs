use {crate::runner::execute_file, std::path::Path};

#[test]
fn test_plus() -> anyhow::Result<()> {
    let file_path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/inputs/plus.rs");
    let stdout = execute_file(file_path)?;
    assert_eq!(stdout, "5\n");
    Ok(())
}
