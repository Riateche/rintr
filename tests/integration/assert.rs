use crate::runner::execute;

#[test]
fn assert_success() {
    execute(
        r#"
fn main() {
    assert!(true);
}
    "#,
    )
    .unwrap();

    execute(
        r#"
fn main() {
    let a = true;
    assert!(a);
}
    "#,
    )
    .unwrap();
}

#[test]
#[should_panic(expected = "assertion failed")]
fn assert_fails() {
    execute(
        r#"
fn main() {
    assert!(false);
}
    "#,
    )
    .unwrap();
}
