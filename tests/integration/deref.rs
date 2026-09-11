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
            let outer = Outer { value: Inner { value: 5 } };
            // One `*` takes one step, so this is `Inner`, not `i32`.
            let _x: i32 = *outer;
        }
        "#,
        @"
    Error: type mismatch: expected `&i32`, provided `&crate::Inner`
        ╭─[ main.rs:28:19 ]
        │
     28 │     let _x: i32 = *outer;
        │                   ───┬──
        │                      ╰──── type mismatch
        │                      │
        │                      ╰──── expected type `&i32` based on this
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
            let outer = Outer { value: Inner { value: 5 } };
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
