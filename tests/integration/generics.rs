use {
    crate::runner::{execute, execute_expecting_error},
    insta::assert_snapshot,
};

#[test]
fn generic_fn() {
    assert_eq!(
        execute(
            r#"
            trait IsOdd {
                fn is_odd(self) -> bool;
            }

            impl IsOdd for u32 {
                fn is_odd(self) -> bool {
                    self % 2_u32 == 1_u32
                }
            }

            impl IsOdd for () {
                fn is_odd(self) -> bool {
                    false
                }
            }

            fn oddness<T: IsOdd>(value: T) -> u32 {
                if value.is_odd() {
                    5
                } else {
                    0
                }
            }

            fn main() {
                println!("{}", oddness(1_u32));
                println!("{}", oddness(2_u32));
                println!("{}", oddness(()));
            }
            "#,
        ),
        "5\n0\n0\n"
    );
}

#[test]
fn generic_fn_two_same_args() {
    assert_eq!(
        execute(
            r#"
            fn equalness<T: PartialEq>(a: T, b: T) -> u32 {
                if a == b {
                    5
                } else {
                    0
                }
            }

            fn main() {
                println!("{}", equalness(1_u32, 3_u32));
                println!("{}", equalness(3_u32, 3_u32));
                println!("{}", equalness(true, true));
                println!("{}", equalness(true, false));
            }
            "#,
        ),
        "0\n5\n5\n0\n"
    );
}

#[test]
fn generic_fn_two_same_args_type_mismatch() {
    assert_snapshot!(execute_expecting_error(
    r#"
    fn equalness<T: PartialEq>(a: T, b: T) -> u32 {
        if a == b {
            5
        } else {
            0
        }
    }

    fn main() {
        println!("{}", equalness(1, true));
    }
    "#),
    @r#"
    Error: type mismatch: expected i32, provided bool
        ╭─[ main.rs:10:33 ]
        │
     10 │     println!("{}", equalness(1, true));
        │                                 ──┬─
        │                                   ╰─── type mismatch
    ────╯
    "#
    );
}

#[test]
fn generic_fn_cannot_infer_type() {
    assert_snapshot!(execute_expecting_error(
    r#"
    fn x<T>() {}

    fn main() {
        x();
    }
    "#),
    @"
    Error: type annotation needed
       ╭─[ main.rs:4:5 ]
       │
     4 │     x();
       │     ┬
       │     ╰── cannot infer type of the type parameter `T` declared on the function `x`
    ───╯
    "
    );
}

#[test]
#[ignore = "requires smarter inference"]
fn generic_fn_infer_from_return_type() {
    assert_eq!(
        execute(
            r#"
            use core::ops::Add;

            fn double<T: Add<Output = T> + Copy>(a: T) -> T {
                a + a
            }

            fn four() -> u32 {
                double(2)
            }

            fn main() {
                println!("{}", four());
            }
            "#,
        ),
        "4\n"
    );
}

#[test]
fn generic_method() {
    assert_eq!(
        execute(
            r#"
            trait IsOdd {
                fn is_odd(self) -> bool;
            }

            impl IsOdd for u32 {
                fn is_odd(self) -> bool {
                    self % 2_u32 == 1_u32
                }
            }

            impl IsOdd for () {
                fn is_odd(self) -> bool {
                    false
                }
            }

            struct S;

            impl S {
                fn oddness<T: IsOdd>(&self, value: T) -> u32 {
                    if value.is_odd() {
                        5
                    } else {
                        0
                    }
                }
            }

            fn main() {
                let s = S;
                println!("{}", s.oddness(1_u32));
                println!("{}", s.oddness(2_u32));
                println!("{}", s.oddness(()));
            }
            "#,
        ),
        "5\n0\n0\n"
    );
}
