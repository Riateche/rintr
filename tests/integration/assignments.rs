use crate::runner::execute;

#[test]
fn simple_assignment() {
    assert_eq!(
        execute(
            r#"
            fn main() {
                let mut x = 1_u32;
                println!("{}", x);
                x = 2_u32;
                println!("{}", x);
                x = 3_u32;
                println!("{}", x);
            }
            "#
        ),
        "1\n2\n3\n"
    );
}
