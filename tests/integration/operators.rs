use crate::{assert_error, runner::assert_output};

#[test]
fn add_provides_type_hint() {
    assert_output(
        r#"
        use core::ops::Add;

        struct S;

        impl Add<u32> for S {
            type Output = Self;
            fn add(self, other: u32) -> Self {
                println!("{}", 100);
                println!("{}", other);
                S
            }
        }

        fn main() {
            let _a = S + 1;
        }

        "#,
        "
        100
        1
        ",
    );
}

#[test]
fn add_no_type_hint_if_two_impls() {
    assert_error!(
        r#"
        use core::ops::Add;

        struct S;

        impl Add<u32> for S {
            type Output = Self;
            fn add(self, other: u32) -> Self {
                println!("{}", 100);
                println!("{}", other);
                S
            }
        }

        impl Add<u64> for S {
            type Output = Self;
            fn add(self, other: u64) -> Self {
                println!("{}", 200);
                println!("{}", other);
                S
            }
        }

        fn main() {
            let _a = S + 1;
        }

        "#,
        @"
    Error: trait `core::ops::arith::Add<i32>` is not implemented for struct `crate::S`
        ╭─[ main.rs:24:16 ]
        │
     24 │     let _a = S + 1;
        │                ┬
        │                ╰── unsupported operator
        │
        ├─[ main.rs:24:16 ]
        │
      5 │ impl Add<u32> for S {
        │ ──┬─
        │   ╰─── `crate::S` implements trait `core::ops::arith::Add<u32>`, not `core::ops::arith::Add<i32>`
        │
     14 │ impl Add<u64> for S {
        │ ──┬─
        │   ╰─── `crate::S` implements trait `core::ops::arith::Add<u64>`, not `core::ops::arith::Add<i32>`
    ────╯
    "
    );
}
