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
        rustc: "cannot add `i32` to `S`",
        @"
    Error: cannot add `i32` to `crate::S`
        ╭─[ main.rs:24:16 ]
        │
     24 │     let _a = S + 1;
        │                ┬
        │                ╰── trait `core::ops::arith::Add<i32>` is not implemented for struct `crate::S`
    ────╯
    "
    );
}

#[test]
fn add_assign_dispatches_to_user_impl() {
    assert_output(
        r#"
        use core::ops::AddAssign;

        struct Counter {
            n: u32,
        }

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

        struct Counter {
            n: u64,
        }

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

        struct Counter {
            n: u32,
        }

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
        rustc: "binary assignment operation `+=` cannot be applied to type `S`",
        @"
    Error: binary assignment operation `+=` cannot be applied to types `crate::S` and `u32`
       ╭─[ main.rs:5:7 ]
       │
     5 │     s += 1_u32;
       │       ─┬
       │        ╰── trait `core::ops::arith::AddAssign<u32>` is not implemented for struct `crate::S`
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

/// `core` writes `char`'s `PartialEq` and `PartialOrd` in terms of the operators they
/// define, exactly as it does for the integers, so both need a built-in override.
#[test]
fn char_comparison() {
    assert_output(
        r#"
        fn main() {
            println!("{}", 'a' == 'a');
            println!("{}", 'a' == 'b');
            println!("{}", 'a' != 'b');
            println!("{}", 'a' < 'b');
            println!("{}", 'a' <= 'a');
            println!("{}", 'a' > 'b');
            println!("{}", 'b' >= 'a');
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
            println!("{}", first == first);
            println!("{}", first == second);
            println!("{}", first != second);
            println!("{}", first < second);
            println!("{}", second > first);
            println!("{}", first >= first);

            let mut b = 7u32;
            let mutable = &mut b as *mut u32;
            println!("{}", mutable == mutable);
            println!("{}", mutable != mutable);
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

            println!(
                "{}",
                three as *const u8 as usize == two as *const u8 as usize
            );
            println!("{}", three == two);
            println!("{}", three == also_three);
            println!("{}", two < three);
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
            println!("{}", compare(&Wrapper { value: 1 }, &Wrapper { value: 1 }));
            println!("{}", compare(&Wrapper { value: 1 }, &Wrapper { value: 2 }));
        }
        "#,
        "
        true
        false
        ",
    );
}

/// An operator on a generic operand dispatches through a bound in scope, including
/// a supertrait of the bound written, or an associated type's declared bound. Writing
/// `BitAnd<Output = Self>` leaves `Rhs` at its default, which is the bounded type itself, and
/// `Shl<u32>` being the only shift in scope makes `1` a `u32`.
#[test]
fn operators_through_supertrait_bounds() {
    assert_output(
        r#"
        use core::ops::{BitAnd, Shl};
        trait Int: BitAnd<Output = Self> + Shl<u32, Output = Self> + Copy {
            fn get(self) -> u32;
        }
        impl Int for u32 {
            fn get(self) -> u32 {
                self
            }
        }
        trait Float {
            type Int: Int;
            fn bits(self) -> Self::Int;
        }
        impl Float for f32 {
            type Int = u32;
            fn bits(self) -> u32 {
                6
            }
        }
        fn param<T: Int>(x: T, mask: T) -> u32 {
            ((x & mask) << 1).get()
        }
        fn projection<F: Float>(f: F) -> u32 {
            let bits = f.bits();
            ((bits & bits) << 2).get()
        }
        fn main() {
            println!("{}", param(6u32, 3));
            println!("{}", projection(1.0f32));
        }
        "#,
        "
        4
        24
        ",
    );
}

/// `core`'s `impl BitOr<NonZero<T>> for T` computes `self | rhs.get()`, whose right operand
/// is not inferred yet when the operator is first looked at. Taking the first impl that
/// accepts it would pick that very impl instead of `T: BitOr<T>`.
#[test]
fn operator_waits_for_right_operand() {
    assert_output(
        r#"
        use core::num::NonZero;
        fn main() {
            let x = 1u32 | NonZero::new(2u32).unwrap();
            println!("{}", x.get());
        }
        "#,
        "
        3
        ",
    );
}

/// An unsuffixed literal operand takes its type from the result of an enclosing operator:
/// every primitive impl, shifts included, returns the type of its left operand.
#[test]
fn literal_operand_inferred_through_nested_operators() {
    assert_output(
        r#"
        fn mask(b: u32) -> u32 {
            (1 << b) - 1
        }
        fn main() {
            let x: u64 = (1 << 40u8) | 1;
            let y: f32 = (1.5 * 2.0) + 1.0;
            println!("{} {} {}", mask(3), x, y == 4.0);
        }
        "#,
        "
        7 1099511627777 true
        ",
    );
}

/// An unsuffixed literal on the left takes the type of a typed number on the right, as the
/// one on the right takes it from the left: only that type implements the operator for it.
/// Shifts are the exception -- any integer shifts by any other.
#[test]
fn literal_left_operand_inferred_from_right_operand() {
    assert_output(
        r#"
        fn main() {
            let x: u64 = 5;
            let r: &u64 = &x;
            let f: f32 = 1.5;
            let mut acc = 0;
            acc += x;
            let mut m = 3;
            m *= r;
            let s = 1 << x;
            println!("{} {} {} {}", 10 + x, 10 + r, 100 - x, 3 * (2 + x));
            println!("{} {} {}", acc, m, s);
            println!("{}", 2.0 * f == 3.0);
        }
        "#,
        "
        15 15 95 21
        5 15 32
        true
        ",
    );
}

/// What is wrong with an operand is said in the words of the operator.
#[test]
fn unary_operator_on_unsupported_type() {
    assert_error!(
        r#"
        struct S;

        fn main() {
            let _a = -S;
        }
        "#,
        rustc: "cannot apply unary operator `-` to type `S`",
        @"
    Error: cannot apply unary operator `-` to type `crate::S`
       ╭─[ main.rs:4:14 ]
       │
     4 │     let _a = -S;
       │              ┬
       │              ╰── trait `core::ops::arith::Neg` is not implemented for struct `crate::S`
    ───╯
    "
    );
}

#[test]
fn comparison_of_unrelated_types() {
    assert_error!(
        r#"
        struct S;

        fn main() {
            let _a = S == 1u8;
        }
        "#,
        rustc: "binary operation `==` cannot be applied to type `S`",
        @"
    Error: can't compare `crate::S` with `u8`
       ╭─[ main.rs:4:16 ]
       │
     4 │     let _a = S == 1u8;
       │                ─┬
       │                 ╰── trait `core::cmp::PartialEq<u8>` is not implemented for struct `crate::S`
    ───╯
    "
    );
}

#[test]
fn bitwise_operator_on_unsupported_type() {
    assert_error!(
        r#"
        struct S;

        fn main() {
            let _a = S & 1u8;
        }
        "#,
        rustc: "no implementation for `S & u8`",
        @"
    Error: no implementation for `crate::S & u8`
       ╭─[ main.rs:4:16 ]
       │
     4 │     let _a = S & 1u8;
       │                ┬
       │                ╰── trait `core::ops::bit::BitAnd<u8>` is not implemented for struct `crate::S`
    ───╯
    "
    );
}

/// Two numbers of different types are one mismatch, whichever `impl` the comparison
/// would have gone to.
#[test]
fn comparison_of_different_integer_types() {
    assert_error!(
        r#"
        fn main() {
            let _a = 1u8 == 2u16;
        }
        "#,
        rustc: [
            "mismatched types",
            "expected `u8`, found `u16`",
        ],
        @"
    Error: type mismatch: expected `u8`, provided `u16`
       ╭─[ main.rs:2:14 ]
       │
     2 │     let _a = 1u8 == 2u16;
       │              ─────┬─────
       │                   ╰─────── type mismatch
    ───╯
    "
    );
}

/// The right operand of a comparison can be of another type than the left one.
#[test]
fn comparison_of_string_and_str() {
    assert_output(
        r#"
        extern crate alloc;

        use alloc::string::String;

        fn main() {
            let s = String::from("a");
            println!("{}", s == "a");
            println!("{}", "b" == s);
        }
        "#,
        "true\nfalse",
    );
}
