//! `dyn Trait`: the type, the rules a trait has to satisfy to become one, and the dispatch.

use crate::{assert_error, runner::assert_output};

#[test]
fn refuses_generic_method() {
    assert_error!(
        r#"
        trait Tr {
            fn f<T>(&self, x: T);
        }

        fn main() {
            let _x: &dyn Tr;
        }
        "#,
        @"
    Error: trait `crate::Tr` cannot be made into a trait object because of method `f`
       ╭─[ main.rs:6:14 ]
       │
     6 │     let _x: &dyn Tr;
       │              ───┬──
       │                 ╰──── a method with generic parameters of its own has no single function to dispatch to
    ───╯
    "
    );
}

#[test]
fn refuses_by_value_receiver() {
    assert_error!(
        r#"
        trait Tr {
            fn f(self);
        }

        fn main() {
            let _x: &dyn Tr;
        }
        "#,
        @"
    Error: trait `crate::Tr` cannot be made into a trait object because of method `f`
       ╭─[ main.rs:6:14 ]
       │
     6 │     let _x: &dyn Tr;
       │              ───┬──
       │                 ╰──── only `&self` and `&mut self` receivers can be dispatched through a trait object
    ───╯
    "
    );
}

#[test]
fn refuses_sized_supertrait() {
    assert_error!(
        r#"
        trait Tr: Sized {
            fn f(&self);
        }

        fn main() {
            let _x: &dyn Tr;
        }
        "#,
        @"
    Error: trait `crate::Tr` cannot be made into a trait object because of `Sized` as a supertrait
       ╭─[ main.rs:6:14 ]
       │
     6 │     let _x: &dyn Tr;
       │              ───┬──
       │                 ╰──── a trait object has no size, so it cannot implement a trait that requires one
    ───╯
    "
    );
}

#[test]
fn refuses_associated_const() {
    assert_error!(
        r#"
        trait Tr {
            const N: u32;
            fn f(&self);
        }

        fn main() {
            let _x: &dyn Tr;
        }
        "#,
        @"
    Error: trait `crate::Tr` cannot be made into a trait object because of associated const `N`
       ╭─[ main.rs:7:14 ]
       │
     7 │     let _x: &dyn Tr;
       │              ───┬──
       │                 ╰──── an associated const cannot be reached through a trait object
    ───╯
    "
    );
}

#[test]
fn refuses_unspecified_associated_type() {
    assert_error!(
        r#"
        trait Tr {
            type A;
            fn f(&self) -> u32;
        }

        fn main() {
            let _x: &dyn Tr;
        }
        "#,
        @"
    Error: the value of the associated type `A` of trait `crate::Tr` must be specified, as in `dyn crate::Tr<A = ...>`
       ╭─[ main.rs:7:14 ]
       │
     7 │     let _x: &dyn Tr;
       │              ───┬──
       │                 ╰──── associated type not specified
    ───╯
    "
    );
}

/// `Self` in the return type is fine once the trait object has fixed what it stands for.
/// This is why `dyn Iterator<Item = u8>` is a trait object and `dyn Iterator` is not.
#[test]
fn accepts_specified_associated_type() {
    assert_output(
        r#"
        trait Tr {
            type A;
            fn f(&self) -> Self::A;
        }

        fn main() {
            let _x: &dyn Tr<A = u8>;
            println!("{}", 1);
        }
        "#,
        "1",
    );
}

#[test]
fn refuses_binding_of_unknown_associated_type() {
    assert_error!(
        r#"
        trait Tr {
            fn f(&self);
        }

        fn main() {
            let _x: &dyn Tr<A = u8>;
        }
        "#,
        @"
    Error: associated type `A` is not declared by trait `crate::Tr` or any of its supertraits
       ╭─[ main.rs:6:21 ]
       │
     6 │     let _x: &dyn Tr<A = u8>;
       │                     ┬
       │                     ╰── no such associated type
    ───╯
    "
    );
}

#[test]
fn refuses_two_principal_traits() {
    assert_error!(
        r#"
        trait A {
            fn f(&self);
        }

        trait B {
            fn g(&self);
        }

        fn main() {
            let _x: &(dyn A + B);
        }
        "#,
        @"
    Error: only auto traits can be added to trait `crate::A`, but `crate::B` is not one
        ╭─[ main.rs:10:23 ]
        │
     10 │     let _x: &(dyn A + B);
        │                       ┬
        │                       ╰── not an auto trait
    ────╯
    "
    );
}

#[test]
fn refuses_unspecified_associated_type_in_supertrait() {
    assert_error!(
        r#"
        trait Tr {
            type A;
        }
        trait Tr2: Tr {
            fn f(&self) -> u32;
        }

        fn main() {
            let _x: &dyn Tr2;
        }
        "#,
        @"
    Error: the value of the associated type `A` of trait `crate::Tr` must be specified, as in `dyn crate::Tr<A = ...>`
       ╭─[ main.rs:9:14 ]
       │
     9 │     let _x: &dyn Tr2;
       │              ───┬───
       │                 ╰───── associated type not specified
    ───╯
    "
    );
}

#[test]
fn accepts_specified_associated_type_in_supertrait() {
    assert_output(
        r#"
        trait Tr {
            type A;
        }
        trait Tr2: Tr {
            fn f(&self) -> u32;
        }

        fn main() {
            let _x: &dyn Tr2<A = u8>;
            println!("{}", 1);
        }
        "#,
        "1",
    );
}

#[test]
fn refuses_unspecified_associated_type_in_supertrait_shadowed_by_other() {
    assert_error!(
        r#"
        trait Tr {
            type A;
        }
        trait Tr2: Tr {
            type A;
            fn f(&self) -> u32;
        }

        fn main() {
            let _x: &dyn Tr2<A = u32>;
        }
        "#,
        @"
    Error: the value of the associated type `A` of trait `crate::Tr` must be specified, as in `dyn crate::Tr<A = ...>`
        ╭─[ main.rs:10:14 ]
        │
     10 │     let _x: &dyn Tr2<A = u32>;
        │              ────────┬───────
        │                      ╰───────── associated type not specified
    ────╯
    "
    );
}

/// Two supertraits declaring the same name shadow nothing, and the syntax has no way to say
/// which was meant.
#[test]
fn refuses_ambiguous_associated_type_between_supertraits() {
    assert_error!(
        r#"
        trait Tr {
            type A;
        }
        trait Tr2 {
            type A;
        }
        trait Tr3: Tr + Tr2 {
            fn f(&self) -> u32;
        }

        fn main() {
            let _x: &dyn Tr3<A = u32>;
        }
        "#,
        @"
    Error: associated type `A` is declared by more than one supertrait of trait `crate::Tr3`
        ╭─[ main.rs:12:22 ]
        │
     12 │     let _x: &dyn Tr3<A = u32>;
        │                      ┬
        │                      ╰── ambiguous associated type
    ────╯
    "
    );
}
