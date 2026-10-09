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

#[test]
fn add_assign_dispatches_to_user_impl() {
    assert_output(
        r#"
        use core::ops::AddAssign;

        struct Counter { n: u32 }

        impl AddAssign<u32> for Counter {
            fn add_assign(&mut self, other: u32) {
                self.n += other;
            }
        }

        fn main() {
            let mut c = Counter { n: 1 };
            c += 2;
            println!("{}", c.n);
            c += 39;
            println!("{}", c.n);
        }
        "#,
        "
        3
        42
        ",
    );
}

/// The one impl for `Counter` fixes what the literal must be, exactly as `Add` does for
/// `S + 1` in [`add_provides_type_hint`].
#[test]
fn add_assign_provides_type_hint() {
    assert_output(
        r#"
        use core::ops::AddAssign;

        struct Counter { n: u64 }

        impl AddAssign<u64> for Counter {
            fn add_assign(&mut self, other: u64) {
                self.n += other;
            }
        }

        fn main() {
            let mut c = Counter { n: 1 };
            c += 2;
            println!("{}", c.n);
        }
        "#,
        "3",
    );
}

/// A `T: AddAssign<u32>` bound resolves the method without any impl to look at, and the
/// same call has to reach a user impl and a built-in override alike.
#[test]
fn add_assign_through_trait_bound() {
    assert_output(
        r#"
        use core::ops::AddAssign;

        struct Counter { n: u32 }

        impl AddAssign<u32> for Counter {
            fn add_assign(&mut self, other: u32) {
                self.n += other;
            }
        }

        fn bump<T: AddAssign<u32>>(x: &mut T) {
            *x += 5_u32;
        }

        fn main() {
            let mut c = Counter { n: 1 };
            bump(&mut c);
            println!("{}", c.n);

            let mut v = 40_u32;
            bump(&mut v);
            println!("{}", v);
        }
        "#,
        "
        6
        45
        ",
    );
}

#[test]
fn add_assign_without_impl() {
    assert_error!(
        r#"
        struct S;

        fn main() {
            let mut s = S;
            s += 1_u32;
        }
        "#,
        @"
    Error: trait `core::ops::arith::AddAssign<u32>` is not implemented for struct `crate::S`
       ╭─[ main.rs:5:7 ]
       │
     5 │     s += 1_u32;
       │       ─┬
       │        ╰── unsupported operator
    ───╯
    "
    );
}

#[test]
fn literal_waits_for_the_operand_that_constrains_it() {
    // `usize` has a `Shl` impl per integer type, so the shift amount is only settled by
    // the numeric fallback, and the shift's own type with it. Taking the fallback for
    // `| 1` in that same pass would ask for `usize: BitOr<i32>`; waiting a pass lets the
    // impl lookup settle it on `usize`.
    assert_output(
        r#"
        fn main() {
            let n: usize = 3;
            let x = n << 1 | 1;
            println!("{}", x);
        }
        "#,
        "7",
    );
}
