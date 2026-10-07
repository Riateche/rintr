use crate::runner::assert_output;

#[test]
#[ignore]
fn try_on_option() {
    assert_output(
        r#"
        fn try_option_some() -> Option<u8> {
            let val = Some(1)?;
            Some(val)
        }

        fn try_option_none() -> Option<u8> {
            let val = None?;
            Some(val)
        }

        fn main() {
            println!("{}", try_option_some());
            println!("{}", try_option_none());
        }
        "#,
        "
        Some(1)
        None
        ",
    );
}
