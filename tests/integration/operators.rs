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
                println_old!("{}", 100);
                println_old!("{}", other);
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
                println_old!("{}", 100);
                println_old!("{}", other);
                S
            }
        }

        impl Add<u64> for S {
            type Output = Self;
            fn add(self, other: u64) -> Self {
                println_old!("{}", 200);
                println_old!("{}", other);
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
            println_old!("{}", c.n);
            c += 39;
            println_old!("{}", c.n);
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
            println_old!("{}", c.n);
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
            println_old!("{}", c.n);

            let mut v = 40_u32;
            bump(&mut v);
            println_old!("{}", v);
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
            println_old!("{}", x);
        }
        "#,
        "7",
    );
}

/// `core` writes `char`'s `PartialEq` and `PartialOrd` in terms of the operators they
/// define, exactly as it does for the integers, so both need a built-in override.
#[test]
fn char_comparison() {
    assert_output(
        r#"
        fn main() {
            println_old!("{}", 'a' == 'a');
            println_old!("{}", 'a' == 'b');
            println_old!("{}", 'a' != 'b');
            println_old!("{}", 'a' < 'b');
            println_old!("{}", 'a' <= 'a');
            println_old!("{}", 'a' > 'b');
            println_old!("{}", 'b' >= 'a');
        }
        "#,
        "
        true
        false
        true
        true
        true
        false
        true
        ",
    );
}

/// A pointer compares by address paired with metadata, and `Ord::cmp` and
/// `PartialOrd::partial_cmp` come out of `<` and `==` rather than needing overrides of
/// their own. A thin pointer has no metadata, so these are address comparisons.
#[test]
fn pointer_comparison() {
    assert_output(
        r#"
        fn main() {
            let a = [1u32, 2];
            let first = &a[0] as *const u32;
            let second = &a[1] as *const u32;
            println_old!("{}", first == first);
            println_old!("{}", first == second);
            println_old!("{}", first != second);
            println_old!("{}", first < second);
            println_old!("{}", second > first);
            println_old!("{}", first >= first);

            let mut b = 7u32;
            let mutable = &mut b as *mut u32;
            println_old!("{}", mutable == mutable);
            println_old!("{}", mutable != mutable);
        }
        "#,
        "
        true
        false
        true
        true
        true
        true
        true
        false
        ",
    );
}

/// `==` on a wide pointer tests the metadata too -- `ptr::addr_eq` exists precisely because
/// `==` does not ignore it -- so two slice pointers over one address with different lengths
/// are unequal, and the shorter one orders first.
#[test]
fn wide_pointer_comparison_includes_metadata() {
    assert_output(
        r#"
        use core::ptr::slice_from_raw_parts;
        fn main() {
            let a = [1u8, 2, 3];
            let base = &a[0] as *const u8;
            let three = slice_from_raw_parts(base, 3);
            let two = slice_from_raw_parts(base, 2);
            let also_three = slice_from_raw_parts(base, 3);

            println_old!("{}", three as *const u8 as usize == two as *const u8 as usize);
            println_old!("{}", three == two);
            println_old!("{}", three == also_three);
            println_old!("{}", two < three);
        }
        "#,
        "
        true
        false
        true
        true
        ",
    );
}

/// `core`'s `impl<F: FnPtr> PartialEq for F` is a blanket impl registered under the
/// "matches anything" key, and `FnPtr` is a compiler builtin that nothing implements. While
/// the operand's type still mentions a parameter, the bound cannot be decided by searching
/// for an impl -- so it has to be decided from the shape of the type, or the blanket impl
/// joins the type's own `PartialEq` impl as a second candidate and `==` becomes ambiguous.
#[test]
fn comparison_of_generic_type_does_not_hit_fn_pointer_blanket_impl() {
    assert_output(
        r#"
        struct Wrapper<T> {
            value: T,
        }

        impl<T: PartialEq> PartialEq for Wrapper<T> {
            fn eq(&self, other: &Self) -> bool {
                self.value == other.value
            }
        }

        fn compare<T: PartialEq>(a: &Wrapper<T>, b: &Wrapper<T>) -> bool {
            a == b
        }

        fn main() {
            println_old!("{}", compare(&Wrapper { value: 1 }, &Wrapper { value: 1 }));
            println_old!("{}", compare(&Wrapper { value: 1 }, &Wrapper { value: 2 }));
        }
        "#,
        "
        true
        false
        ",
    );
}
