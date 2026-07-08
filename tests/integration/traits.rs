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

#[test]
#[ignore]
fn trait_associated_const() {
    assert_eq!(
        execute(
            r#"
            enum X {
                Y,
                Z,
            }

            trait A {
                const C: u32;
            }

            impl A for X {
                const C: u32 = 2;
            }

            fn main() {
                println!("{}", X::C);
                println!("{}", <X as A>::C);
            }
            "#,
        ),
        "2\n2\n"
    );
}
