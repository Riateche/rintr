use crate::runner::execute;

#[test]
fn simple_assignment() {
    let output = execute(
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
    )
    .unwrap();
    assert_eq!(output, "1\n2\n3\n");
}
