use crate::runner::execute;

#[test]
fn option_some() {
    assert_eq!(
        execute(
            r#"
            fn main() {
                let a = ::core::option::Option::Some(1);
                println!("{}", a);
            }
            "#,
        ),
        "Some(1)\n"
    );
}
