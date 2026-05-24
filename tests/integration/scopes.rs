use crate::runner::execute;

#[test]
fn scopes() -> anyhow::Result<()> {
    let stdout = execute(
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
    assert_eq!(stdout, "1\n2\n1\n");
    Ok(())
}
