use crate::runner::execute;

#[test]
#[ignore]
fn trait_impl() {
    let stdout = execute(
        r#"
enum X {
    A,
    B,
}

trait Print {
    fn print(self);
}

impl Print for X {
    fn print(self) {
        println!("{}", self);
    }
}

fn main() {
    X::A.print();
}
"#,
    )
    .unwrap();
    assert_eq!(stdout, "A\n");
}
