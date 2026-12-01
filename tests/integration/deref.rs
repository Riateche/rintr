//! Dereferencing through user `Deref` / `DerefMut` implementations.
//!
//! The `*` operator on a non-reference is sugar for `*Deref::deref(&x)`. The tests here
//! that call `deref` by name are the ones that pin down what the operator relies on:
//! that an impl whose method returns `&Self::Target` can be resolved at all, which
//! requires resolving the impl that is currently being resolved.

use crate::{assert_error, runner::assert_output};

#[test]
fn explicit_deref_method_call() {
    assert_output(
        r#"
        use core::ops::Deref;

        struct MyBox {
            value: i32,
        }

        impl Deref for MyBox {
            type Target = i32;
            fn deref(&self) -> &i32 {
                &self.value
            }
        }

        fn main() {
            let b = MyBox { value: 5 };
            println!("{}", *b.deref());
        }
        "#,
        "5",
    );
}

#[test]
fn explicit_deref_method_call_with_associated_return_type() {
    assert_output(
        r#"
        use core::ops::Deref;

        struct MyBox<T> {
            value: T,
        }

        impl<T> Deref for MyBox<T> {
            type Target = T;
            fn deref(&self) -> &Self::Target {
                &self.value
            }
        }

        fn main() {
            // The annotation is needed because a generic struct literal does not yet
            // infer its parameter from the field value.
            let b: MyBox<i64> = MyBox { value: 5 };
            println!("{}", *b.deref());
        }
        "#,
        "5",
    );
}

#[test]
fn deref_operator_reads_through_custom_impl() {
    assert_output(
        r#"
        use core::ops::Deref;

        struct MyBox {
            value: i32,
        }

        impl Deref for MyBox {
            type Target = i32;
            fn deref(&self) -> &i32 {
                &self.value
            }
        }

        fn main() {
            let b = MyBox { value: 5 };
            let x = *b;
            println!("{}", x);
            println!("{}", *b);
            let ref1 = &b;
            println!("{}", **ref1);
        }
        "#,
        "
        5
        5
        5
        ",
    );
}

#[test]
fn deref_operator_on_generic_box() {
    assert_output(
        r#"
        use core::ops::Deref;

        struct MyBox<T> {
            value: T,
        }

        impl<T> Deref for MyBox<T> {
            type Target = T;
            fn deref(&self) -> &Self::Target {
                &self.value
            }
        }

        fn main() {
            let a: MyBox<i32> = MyBox { value: 5 };
            let b: MyBox<u64> = MyBox { value: 700 };
            println!("{}", *a);
            println!("{}", *b);
        }
        "#,
        "
        5
        700
        ",
    );
}

#[test]
fn deref_assign_with_type_annotation() {
    assert_output(
        r#"
        use core::ops::Deref;

        struct MyBox {
            value: i64,
        }

        impl Deref for MyBox {
            type Target = i64;
            fn deref(&self) -> &i64 {
                &self.value
            }
        }

        fn main() {
            let b = MyBox { value: 5 };
            let x: i64 = *b;
            println!("{}", x);
        }
        "#,
        "5",
    );
}

#[test]
fn deref_operator_is_single_step() {
    assert_error!(
        r#"
        use core::ops::Deref;

        struct Inner {
            value: i32,
        }

        impl Deref for Inner {
            type Target = i32;
            fn deref(&self) -> &i32 {
                &self.value
            }
        }

        struct Outer {
            value: Inner,
        }

        impl Deref for Outer {
            type Target = Inner;
            fn deref(&self) -> &Inner {
                &self.value
            }
        }

        fn main() {
            let outer = Outer {
                value: Inner { value: 5 },
            };
            // One `*` takes one step, so this is `Inner`, not `i32`.
            let _x: i32 = *outer;
        }
        "#,
        rustc: [
            "mismatched types",
            "expected `i32`, found `Inner`",
        ],
        @"
    Error: type mismatch: expected `i32`, provided `crate::Inner`
        ╭─[ main.rs:30:19 ]
        │
     30 │     let _x: i32 = *outer;
        │             ─┬─   ───┬──
        │              │       ╰──── type mismatch
        │              │
        │              ╰──────────── expected due to this
    ────╯
    "
    );
}

#[test]
fn double_deref_operator() {
    assert_output(
        r#"
        use core::ops::Deref;

        struct Inner {
            value: i32,
        }

        impl Deref for Inner {
            type Target = i32;
            fn deref(&self) -> &i32 {
                &self.value
            }
        }

        struct Outer {
            value: Inner,
        }

        impl Deref for Outer {
            type Target = Inner;
            fn deref(&self) -> &Inner {
                &self.value
            }
        }

        fn main() {
            let outer = Outer {
                value: Inner { value: 5 },
            };
            println!("{}", **outer);
        }
        "#,
        "5",
    );
}

#[test]
fn missing_deref() {
    assert_error!(
        r#"
        fn main() {
            println!("{}", *true);
        }
        "#,
        rustc: "type `bool` cannot be dereferenced",
        @r#"
    Error: primitive type `bool` cannot be dereferenced
       ╭─[ main.rs:2:20 ]
       │
     2 │     println!("{}", *true);
       │                    ──┬──
       │                      ╰──── not a reference
    ───╯
    "#
    );
}

#[test]
fn deref_mut_assignment() {
    assert_output(
        r#"
        use core::ops::{Deref, DerefMut};

        struct MyBox {
            value: i32,
        }

        impl Deref for MyBox {
            type Target = i32;
            fn deref(&self) -> &i32 {
                &self.value
            }
        }

        impl DerefMut for MyBox {
            fn deref_mut(&mut self) -> &mut i32 {
                &mut self.value
            }
        }

        fn main() {
            let mut b = MyBox { value: 5 };
            *b = 7;
            println!("{}", *b);
            println!("{}", b.value);
        }
        "#,
        "
        7
        7",
    );
}

#[test]
fn deref_mut_through_mutable_reference() {
    assert_output(
        r#"
        use core::ops::{Deref, DerefMut};

        struct MyBox {
            value: i32,
        }

        impl Deref for MyBox {
            type Target = i32;
            fn deref(&self) -> &i32 {
                &self.value
            }
        }

        impl DerefMut for MyBox {
            fn deref_mut(&mut self) -> &mut i32 {
                &mut self.value
            }
        }

        fn main() {
            let mut b = MyBox { value: 5 };
            {
                let r = &mut *b;
                *r = 9;
            }
            println!("{}", b.value);
        }
        "#,
        "9",
    );
}

#[test]
fn deref_only_type_in_mutable_position() {
    assert_error!(
        r#"
        use core::ops::Deref;

        struct MyBox {
            value: i32,
        }

        impl Deref for MyBox {
            type Target = i32;
            fn deref(&self) -> &i32 {
                &self.value
            }
        }

        fn main() {
            let mut b = MyBox { value: 5 };
            *b = 7;
        }
        "#,
        rustc: "cannot assign to data in dereference of `MyBox`",
        @"
    Error: struct `crate::MyBox` cannot be dereferenced as mutable
        ╭─[ main.rs:16:5 ]
        │
     16 │     *b = 7;
        │     ─┬
        │      ╰── `DerefMut` is not implemented
    ────╯
    "
    );
}

#[test]
fn deref_mut_survives_generic_substitution() {
    assert_output(
        r#"
        use core::ops::{Deref, DerefMut};

        struct MyBox<T> {
            value: T,
        }

        impl<T> Deref for MyBox<T> {
            type Target = T;
            fn deref(&self) -> &Self::Target {
                &self.value
            }
        }

        // Spelled `&mut T` rather than `&mut Self::Target`: an associated type declared
        // in a sibling impl does not resolve for a generic self type.
        impl<T> DerefMut for MyBox<T> {
            fn deref_mut(&mut self) -> &mut T {
                &mut self.value
            }
        }

        // Generic over the payload, so the body is analysed once and substituted per
        // call: if `is_mutable_place` were dropped by substitution, the second call
        // would dispatch to `Deref` and fail to type-check.
        fn replace<T>(b: &mut MyBox<T>, value: T) {
            **b = value;
        }

        fn main() {
            let mut a: MyBox<i32> = MyBox { value: 1 };
            let mut b: MyBox<u64> = MyBox { value: 2 };
            replace(&mut a, 10);
            replace(&mut b, 20);
            println!("{}", a.value);
            println!("{}", b.value);
        }
        "#,
        "
        10
        20",
    );
}

#[test]
fn method_call_through_deref() {
    assert_output(
        r#"
        use core::ops::{Deref, DerefMut};

        struct Inner {
            value: i32,
        }

        impl Inner {
            fn get(&self) -> i32 {
                self.value
            }

            fn set(&mut self, value: i32) {
                self.value = value;
            }
        }

        struct MyBox {
            inner: Inner,
        }

        impl Deref for MyBox {
            type Target = Inner;
            fn deref(&self) -> &Inner {
                &self.inner
            }
        }

        impl DerefMut for MyBox {
            fn deref_mut(&mut self) -> &mut Inner {
                &mut self.inner
            }
        }

        fn main() {
            let mut b = MyBox {
                inner: Inner { value: 5 },
            };
            println!("{}", b.get());
            b.set(9);
            println!("{}", b.get());
            println!("{}", b.inner.value);
        }
        "#,
        "
        5
        9
        9
        ",
    );
}

#[test]
fn method_call_through_two_deref_steps() {
    assert_output(
        r#"
        use core::ops::Deref;

        struct Inner {
            value: i32,
        }

        impl Inner {
            fn get(&self) -> i32 {
                self.value
            }
        }

        struct Middle {
            inner: Inner,
        }

        impl Deref for Middle {
            type Target = Inner;
            fn deref(&self) -> &Inner {
                &self.inner
            }
        }

        struct Outer {
            middle: Middle,
        }

        impl Deref for Outer {
            type Target = Middle;
            fn deref(&self) -> &Middle {
                &self.middle
            }
        }

        fn main() {
            let outer = Outer {
                middle: Middle {
                    inner: Inner { value: 7 },
                },
            };
            println!("{}", outer.get());
        }
        "#,
        "7",
    );
}

#[test]
fn mutable_method_through_deref_without_deref_mut() {
    assert_error!(
        r#"
        use core::ops::Deref;

        struct Inner {
            value: i32,
        }

        impl Inner {
            fn set(&mut self, value: i32) {
                self.value = value;
            }
        }

        struct MyBox {
            inner: Inner,
        }

        impl Deref for MyBox {
            type Target = Inner;
            fn deref(&self) -> &Inner {
                &self.inner
            }
        }

        fn main() {
            let mut b = MyBox {
                inner: Inner { value: 5 },
            };
            b.set(9);
        }
        "#,
        rustc: "cannot borrow data in dereference of `MyBox` as mutable",
        @"
    Error: struct `crate::MyBox` cannot be dereferenced as mutable
        ╭─[ main.rs:28:5 ]
        │
     28 │     b.set(9);
        │     ┬
        │     ╰── `DerefMut` is not implemented
    ────╯
    "
    );
}

#[test]
fn method_not_found_through_deref_chain() {
    assert_error!(
        r#"
        use core::ops::Deref;

        struct Inner {
            value: i32,
        }

        struct MyBox {
            inner: Inner,
        }

        impl Deref for MyBox {
            type Target = Inner;
            fn deref(&self) -> &Inner {
                &self.inner
            }
        }

        fn main() {
            let b = MyBox {
                inner: Inner { value: 5 },
            };
            b.nope();
        }
        "#,
        rustc: "no method named `nope` found for struct `MyBox` in the current scope",
        @"
    Error: no method `nope` found for struct `crate::MyBox` in the current scope
        ╭─[ main.rs:22:7 ]
        │
     22 │     b.nope();
        │       ──┬─
        │         ╰─── unresolved name
    ────╯
    "
    );
}

#[test]
fn infinite_deref() {
    assert_error!(
        r#"
        use core::ops::Deref;

        struct MyBox {}

        impl Deref for MyBox {
            type Target = MyBox;
            fn deref(&self) -> &MyBox {
                self
            }
        }

        fn main() {
            let b = MyBox {};
            b.nope();
        }
        "#,
        rustc: "no method named `nope` found for struct `MyBox` in the current scope",
        @"
    Error: no method `nope` found for struct `crate::MyBox` in the current scope
        ╭─[ main.rs:14:7 ]
        │
     14 │     b.nope();
        │       ──┬─
        │         ╰─── unresolved name
    ────╯
    "
    );
}

#[test]
fn field_access_through_deref() {
    assert_output(
        r#"
        use core::ops::{Deref, DerefMut};

        struct Inner {
            value: i32,
        }

        struct MyBox {
            inner: Inner,
        }

        impl Deref for MyBox {
            type Target = Inner;
            fn deref(&self) -> &Inner {
                &self.inner
            }
        }

        impl DerefMut for MyBox {
            fn deref_mut(&mut self) -> &mut Inner {
                &mut self.inner
            }
        }

        fn main() {
            let mut b = MyBox {
                inner: Inner { value: 5 },
            };
            println!("{}", b.value);
            b.value = 8;
            println!("{}", b.value);
            println!("{}", b.inner.value);
        }
        "#,
        "
        5
        8
        8
        ",
    );
}

#[test]
fn field_on_smart_pointer_shadows_field_on_target() {
    assert_output(
        r#"
        use core::ops::Deref;

        struct Inner {
            value: i32,
        }

        struct MyBox {
            value: i32,
            inner: Inner,
        }

        impl Deref for MyBox {
            type Target = Inner;
            fn deref(&self) -> &Inner {
                &self.inner
            }
        }

        fn main() {
            let b = MyBox {
                value: 1,
                inner: Inner { value: 2 },
            };
            // `MyBox` has its own `value`, so no deref step is taken.
            println!("{}", b.value);
            println!("{}", b.inner.value);
        }
        "#,
        "
        1
        2
        ",
    );
}

#[test]
fn field_access_through_two_deref_steps() {
    assert_output(
        r#"
        use core::ops::Deref;

        struct Inner {
            value: i32,
        }

        struct Middle {
            inner: Inner,
        }

        impl Deref for Middle {
            type Target = Inner;
            fn deref(&self) -> &Inner {
                &self.inner
            }
        }

        struct Outer {
            middle: Middle,
        }

        impl Deref for Outer {
            type Target = Middle;
            fn deref(&self) -> &Middle {
                &self.middle
            }
        }

        fn main() {
            let outer = Outer {
                middle: Middle {
                    inner: Inner { value: 7 },
                },
            };
            println!("{}", outer.value);
        }
        "#,
        "7",
    );
}

#[test]
fn missing_field_through_deref_chain() {
    assert_error!(
        r#"
        use core::ops::Deref;

        struct Inner {
            value: i32,
        }

        struct MyBox {
            inner: Inner,
        }

        impl Deref for MyBox {
            type Target = Inner;
            fn deref(&self) -> &Inner {
                &self.inner
            }
        }

        fn main() {
            let b = MyBox {
                inner: Inner { value: 5 },
            };
            println!("{}", b.nope);
        }
        "#,
        rustc: "no field `nope` on type `MyBox`",
        @r#"
    Error: no field `nope` on struct `crate::MyBox`
        ╭─[ main.rs:22:20 ]
        │
     22 │     println!("{}", b.nope);
        │                    ┬
        │                    ╰── unknown field
    ────╯
    "#
    );
}

#[test]
fn mutable_field_access_through_deref_survives_generic_substitution() {
    assert_output(
        r#"
        use core::ops::{Deref, DerefMut};

        struct Inner {
            value: i32,
        }

        struct MyBox<T> {
            inner: Inner,
            tag: T,
        }

        impl<T> Deref for MyBox<T> {
            type Target = Inner;
            fn deref(&self) -> &Inner {
                &self.inner
            }
        }

        impl<T> DerefMut for MyBox<T> {
            fn deref_mut(&mut self) -> &mut Inner {
                &mut self.inner
            }
        }

        // Analysed once and substituted per call: if `is_mutable_place` were dropped by
        // substitution, the deref inserted here would go through `Deref` and the write
        // would fail to type-check.
        fn bump<T>(b: &mut MyBox<T>) {
            b.value = b.value + 1;
        }

        fn main() {
            let mut a: MyBox<i32> = MyBox {
                inner: Inner { value: 5 },
                tag: 0,
            };
            let mut b: MyBox<u64> = MyBox {
                inner: Inner { value: 50 },
                tag: 0,
            };
            bump(&mut a);
            bump(&mut b);
            println!("{}", a.inner.value);
            println!("{}", b.inner.value);
        }
        "#,
        "
        6
        51
        ",
    );
}

#[test]
fn deref_coercion_in_function_argument() {
    assert_output(
        r#"
        use core::ops::Deref;

        struct MyBox {
            value: i32,
        }

        impl Deref for MyBox {
            type Target = i32;
            fn deref(&self) -> &i32 {
                &self.value
            }
        }

        fn show(value: &i32) {
            println!("{}", *value);
        }

        fn main() {
            let b = MyBox { value: 5 };
            show(&b);
        }
        "#,
        "5",
    );
}

/// A `let` with a type is a coercion site too, not only an argument position.
#[test]
fn deref_coercion_in_let_ascription() {
    assert_output(
        r#"
        use core::ops::{Deref, DerefMut};

        struct MyBox {
            value: i32,
        }

        impl Deref for MyBox {
            type Target = i32;
            fn deref(&self) -> &i32 {
                &self.value
            }
        }

        impl DerefMut for MyBox {
            fn deref_mut(&mut self) -> &mut i32 {
                &mut self.value
            }
        }

        fn main() {
            let mut b = MyBox { value: 5 };
            let r: &i32 = &b;
            println!("{}", *r);
            let m: &mut i32 = &mut b;
            *m = 9;
            println!("{}", b.value);
        }
        "#,
        "
        5
        9
        ",
    );
}

#[test]
fn mutable_deref_coercion_in_function_argument() {
    assert_output(
        r#"
        use core::ops::{Deref, DerefMut};

        struct MyBox {
            value: i32,
        }

        impl Deref for MyBox {
            type Target = i32;
            fn deref(&self) -> &i32 {
                &self.value
            }
        }

        impl DerefMut for MyBox {
            fn deref_mut(&mut self) -> &mut i32 {
                &mut self.value
            }
        }

        fn bump(value: &mut i32) {
            *value = *value + 1;
        }

        fn main() {
            let mut b = MyBox { value: 5 };
            bump(&mut b);
            println!("{}", b.value);
        }
        "#,
        "6",
    );
}

#[test]
fn deref_coercion_through_two_steps() {
    assert_output(
        r#"
        use core::ops::Deref;

        struct Inner {
            value: i32,
        }

        impl Deref for Inner {
            type Target = i32;
            fn deref(&self) -> &i32 {
                &self.value
            }
        }

        struct Outer {
            inner: Inner,
        }

        impl Deref for Outer {
            type Target = Inner;
            fn deref(&self) -> &Inner {
                &self.inner
            }
        }

        fn show(value: &i32) {
            println!("{}", *value);
        }

        fn main() {
            let outer = Outer {
                inner: Inner { value: 9 },
            };
            show(&outer);
        }
        "#,
        "9",
    );
}

#[test]
fn no_deref_coercion_without_impl() {
    assert_error!(
        r#"
        struct MyBox {
            value: i32,
        }

        fn show(value: &i32) {
            println!("{}", *value);
        }

        fn main() {
            let b = MyBox { value: 5 };
            show(&b);
        }
        "#,
        rustc: [
            "mismatched types",
            "expected `&i32`, found `&MyBox`",
        ],
        @"
    Error: type mismatch: expected `&i32`, provided `&crate::MyBox`
        ╭─[ main.rs:11:10 ]
        │
     11 │     show(&b);
        │          ─┬
        │           ╰── type mismatch
    ────╯
    "
    );
}

#[test]
fn no_deref_coercion_from_shared_to_mutable() {
    assert_error!(
        r#"
        use core::ops::{Deref, DerefMut};

        struct MyBox {
            value: i32,
        }

        impl Deref for MyBox {
            type Target = i32;
            fn deref(&self) -> &i32 {
                &self.value
            }
        }

        impl DerefMut for MyBox {
            fn deref_mut(&mut self) -> &mut i32 {
                &mut self.value
            }
        }

        fn bump(value: &mut i32) {
            *value = *value + 1;
        }

        fn main() {
            let b = MyBox { value: 5 };
            bump(&b);
        }
        "#,
        rustc: [
            "mismatched types",
            "types differ in mutability",
        ],
        @"
    Error: type mismatch: expected `&mut i32`, provided `&crate::MyBox`
        ╭─[ main.rs:26:10 ]
        │
     26 │     bump(&b);
        │          ─┬
        │           ╰── type mismatch
    ────╯
    "
    );
}

#[test]
fn deref_coercion_for_plain_ref() {
    assert_output(
        r#"
        fn show(value: &i32) {
            println!("{}", *value);
        }

        fn main() {
            let a = 1;
            show(&&1);
        }
        "#,
        "1",
    );
}

/// The coercion is found while the type behind the reference is still being inferred, and
/// is what settles it.
#[test]
fn deref_coercion_of_partly_inferred_type() {
    assert_output(
        r#"
        extern crate alloc;

        use alloc::vec::Vec;

        fn count(items: &[u8]) -> usize {
            items.len()
        }

        fn main() {
            let mut items = Vec::new();
            println!("{}", count(&items));
            items.push(1);
            println!("{}", count(&items));
        }
        "#,
        "0\n1",
    );
}

#[test]
fn deref_coercion_of_reference_to_mutable_reference() {
    assert_output(
        r#"
        fn increment(value: &mut i32) {
            *value += 1;
        }

        fn main() {
            let mut a = 1;
            let mut r = &mut a;
            increment(&mut r);
            println!("{}", a);
        }
        "#,
        "2",
    );
}
