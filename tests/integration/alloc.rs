use crate::runner::execute;

#[test]
#[ignore]
fn string() -> anyhow::Result<()> {
    assert_eq!(
        execute(
            r#"
            fn main() {
                let a = ::alloc::string::String::new();
            }
            "#,
        ),
        ""
    );
    Ok(())
}
