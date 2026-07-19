use crate::runner::assert_output;

#[test]
fn simple_assignment() {
    assert_output(
        r#"
        fn main() {
            let mut x = 1_u32;
            println!("{}", x);
            x = 2_u32;
            println!("{}", x);
            x = 3_u32;
            println!("{}", x);
        }
        "#,
        "
        1
        2
        3
        ",
    );
}
