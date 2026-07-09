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
fn generic_trait_impl() {
    assert_eq!(
        execute(
            r#"
            enum X {
                A,
                B,
            }

            trait Print<T> {
                fn print(self, x: T);
            }

            impl Print<u32> for X {
                fn print(self, x: u32) {
                    println!("{}", self);
                    println!("{}", x);
                }
            }

            fn main() {
                X::A.print(2);
            }
            "#,
        ),
        "A\n2\n"
    );
}

#[test]
fn custom_add_impl() {
    assert_eq!(
        execute(
            r#"
            use core::ops::Add;

            struct S(u32);

            impl Add for S {
                type Output = S;
                fn add(self, other: S) -> S {
                    S(self.0 + other.0)
                }
            }

            fn main() {
                println!("{}", S(2) + S(2));
            }
            "#,
        ),
        "S(4)\n"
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
