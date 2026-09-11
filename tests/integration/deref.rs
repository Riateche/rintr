//! Dereferencing through user `Deref` / `DerefMut` implementations.
//!
//! The `*` operator on a non-reference is sugar for `*Deref::deref(&x)`. The tests here
//! that call `deref` by name are the ones that pin down what the operator relies on:
//! that an impl whose method returns `&Self::Target` can be resolved at all, which
//! requires resolving the impl that is currently being resolved.

use crate::runner::assert_output;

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
