use {
    crate::runner::{execute, execute_expecting_error},
    insta::assert_snapshot,
};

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
fn custom_add_impl_dispatches_based_on_rhs_type() {
    assert_eq!(
        execute(
            r#"
            use core::ops::Add;

            struct S(u32);

            impl Add for S {
                type Output = S;
                fn add(self, other: S) -> S {
                    println!("{}", 10);
                    S(self.0 + other.0)
                }
            }

            impl Add<u32> for S {
                type Output = S;
                fn add(self, other: u32) -> S {
                    println!("{}", 20);
                    S(self.0 + other)
                }
            }

            fn main() {
                println!("{}", S(2) + S(2));
                println!("{}", S(2) + 3u32);
            }
            "#,
        ),
        "10\nS(4)\n20\nS(5)\n"
    );
}

#[test]
fn missing_add_impl() {
    assert_snapshot!(execute_expecting_error(
    r#"
    struct S(u32);
    fn main() {
        S(1) + S(2);
    }
    "#),
    @"
    Error: trait `core::ops::arith::Add<struct `crate::S`>` is not implemented for `struct `crate::S``
       ╭─[ main.rs:3:10 ]
       │
     3 │     S(1) + S(2);
       │          ┬
       │          ╰── unsupported operator
    ───╯
    ");
}

#[test]
fn missing_add_impl_other_type() {
    assert_snapshot!(execute_expecting_error(
    r#"
    use core::ops::Add;

    struct S(u32);

    impl Add for S {
        type Output = S;
        fn add(self, other: S) -> S {
            println!("{}", 10);
            S(self.0 + other.0)
        }
    }
    fn main() {
        S(1) + S(2);
        S(1) + ();
    }
    "#),
    @"
    Error: trait `core::ops::arith::Add<()>` is not implemented for `struct `crate::S``
        ╭─[ main.rs:14:10 ]
        │
     14 │     S(1) + ();
        │          ┬
        │          ╰── unsupported operator
    ────╯
    ");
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

#[test]
fn trait_impl_fully_qualified_call() {
    assert_eq!(
        execute(
            r#"
            enum X {
                A,
                B,
                C,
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
                X::print(X::A);
                <X as Print>::print(X::B);
                <X>::print(X::C);
            }
            "#,
        ),
        "A\nB\nC\n"
    );
}
