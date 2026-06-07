use crate::runner::execute;

#[test]
fn trait_impl() {
    assert_eq!(
        execute(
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
        ),
        "A\n"
    );
}
