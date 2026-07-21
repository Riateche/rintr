use {
    crate::{
        assert_error,
        runner::{assert_output, execute_expecting_error},
    },
    insta::assert_snapshot,
};

#[test]
fn generic_fn() {
    assert_output(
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
        "
        5
        0
        0",
    );
}

#[test]
fn generic_fn_two_same_args() {
    assert_output(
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
        "
        0
        5
        5
        0",
    );
}

#[test]
fn generic_fn_two_same_args_type_mismatch() {
    assert_error!(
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
        "#,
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
    assert_error!(
        r#"
        fn x<T>() {}

        fn main() {
            x();
        }
        "#,
        @"
    Error: type annotation needed
       ╭─[ main.rs:4:5 ]
       │
     4 │     x();
       │     ─┬─
       │      ╰─── cannot infer type of the type parameter `T`
       │
       ├─[ main.rs:4:5 ]
       │
     1 │ fn x<T>() {}
       │      ┬
       │      ╰── type parameter defined here
    ───╯
    "
    );
}

#[test]
#[ignore = "requires smarter inference"]
fn generic_fn_infer_from_return_type() {
    assert_output(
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
        "4",
    );
}

#[test]
fn generic_fn_unsatisfied_bound() {
    assert_error!(
        r#"
        fn x<T: Clone>(value: T) {}
        struct S;
        fn main() {
            x(S);
        }
        "#,
        @"
    Error: the trait bound `crate::S: core::clone::Clone` is not satisfied
       ╭─[ main.rs:4:5 ]
       │
     4 │     x(S);
       │     ──┬─
       │       ╰─── unsatisfied trait bound
       │
       ├─[ main.rs:4:5 ]
       │
     1 │ fn x<T: Clone>(value: T) {}
       │      ────┬───
       │          ╰───── trait bound introduced here
    ───╯
    "
    );
}

#[test]
fn generic_fn_unsatisfied_bound_in_where() {
    assert_error!(
        r#"
        fn x<T>(value: T) where T: Clone {}
        struct S;
        fn main() {
            x(S);
        }
        "#,
        @"
    Error: the trait bound `crate::S: core::clone::Clone` is not satisfied
       ╭─[ main.rs:4:5 ]
       │
     4 │     x(S);
       │     ──┬─
       │       ╰─── unsatisfied trait bound
       │
       ├─[ main.rs:4:5 ]
       │
     1 │ fn x<T>(value: T) where T: Clone {}
       │                         ────┬───
       │                             ╰───── trait bound introduced here
    ───╯
    "
    );
}

#[test]
fn generic_method() {
    assert_output(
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
        "
        5
        0
        0",
    );
}

#[test]
fn generic_struct() {
    assert_output(
        r#"
        struct S<T> {
            value: T,
        }

        impl<T> S<T> {
            fn new(value: T) -> Self {
                Self { value }
            }
        }

        fn main() {
            println!("{}", S::new(1));
        }
        "#,
        "S { value: 1 }",
    );
}

#[test]
fn generic_enum_variant_doesnt_conflict_with_param() {
    assert_output(
        r#"
        enum E<T> {
            T(T),
            U,
        }

        impl<T> E<T> {
            fn new(value: T) -> Self {
                Self::T(value)
            }
        }

        fn main() {
            println!("{}", E::new(1));
            println!("{}", E::T(2));
            println!("{}", E::<u32>::U);
        }
        "#,
        "
        T(1)
        T(2)
        U
        ",
    );
}

#[test]
fn generic_fn_associated_fn() {
    assert_output(
        r#"
        trait IsOdd {
            fn is_odd(self) -> bool;
            fn first() -> Self;
        }

        impl IsOdd for u32 {
            fn is_odd(self) -> bool {
                self % 2_u32 == 1_u32
            }
            fn first() -> Self {
                1
            }
        }

        impl IsOdd for () {
            fn is_odd(self) -> bool {
                false
            }
            fn first() -> () {
                ()
            }
        }

        fn oddness<T: IsOdd + Copy>(value: T) -> T {
            if value.is_odd() {
                value
            } else {
                T::first()
            }
        }

        fn main() {
            println!("{}", oddness(3_u32));
            println!("{}", oddness(2_u32));
            println!("{}", oddness(()));
        }
        "#,
        "
        3
        1
        ()",
    );
}

#[test]
fn generic_method_uses_trait_bound() {
    assert_output(
        r#"
        trait Tr {
            fn f(self);
        }
        struct A;
        impl A {
            fn x<T: Tr>(self, value: T) {
                value.f();
            }
        }

        struct S;
        impl Tr for S {
            fn f(self) {
                println!("{}", 1);
            }
        }
        fn main() {
            A.x(S);
        }
        "#,
        "1",
    );
}

#[test]
fn generic_method_unsatisfied_bound() {
    assert_error!(
        r#"
        trait Tr {
            fn f(self);
        }
        struct A;
        impl A {
            fn x<T: Tr>(self, value: T) {
                value.f();
            }
        }

        struct S;
        fn main() {
            A.x(S);
        }
        "#,
        @"
    Error: the trait bound `crate::S: crate::Tr` is not satisfied
        ╭─[ main.rs:13:5 ]
        │
     13 │     A.x(S);
        │     ───┬──
        │        ╰──── unsatisfied trait bound
        │
        ├─[ main.rs:13:5 ]
        │
      6 │     fn x<T: Tr>(self, value: T) {
        │          ──┬──
        │            ╰──── trait bound introduced here
    ────╯
    "
    );
}

#[test]
fn generic_method_uses_impl_bound() {
    assert_output(
        r#"
        trait Tr {
            fn f(self);
        }
        struct A<T>(T);
        impl<T: Tr> A<T> {
            fn x(self) {
                self.0.f();
            }
        }

        struct S;
        impl Tr for S {
            fn f(self) {
                println!("{}", 1);
            }
        }
        fn main() {
            A(S).x();
        }
        "#,
        "1",
    );
}

#[test]
fn generic_method_unsatisfied_impl_bound() {
    assert_error!(
        r#"
        trait Tr {
            fn f(self);
        }
        struct A<T>(T);
        impl<T: Tr> A<T> {
            fn x(self) {
                self.0.f();
            }
        }

        struct S;
        fn main() {
            A(S).x();
        }
        "#,
        @"
    Error: no method `x` found for struct `crate::A<crate::S>` in the current scope
        ╭─[ main.rs:13:10 ]
        │
     13 │     A(S).x();
        │          ┬
        │          ╰── unresolved name
        │
        ├─[ main.rs:13:10 ]
        │
      6 │     fn x(self) {
        │        ┬
        │        ╰── method `x` is unavailable: the trait bound `crate::S: crate::Tr` is not satisfied
        │
        ├─[ main.rs:13:10 ]
        │
      5 │ impl<T: Tr> A<T> {
        │      ──┬──
        │        ╰──── trait bound introduced here
    ────╯
    "
    );
}

#[test]
fn generic_trait_impl_uses_impl_bound() {
    assert_output(
        r#"
        trait Tr {
            fn f(self);
        }

        trait Tr2 {
            fn f2(self);
        }

        struct A<T>(T);

        impl<T: Tr> Tr2 for A<T> {
            fn f2(self) {
                self.0.f();
            }
        }

        struct S;
        impl Tr for S {
            fn f(self) {
                println!("{}", 1);
            }
        }

        fn main() {
            A(S).f2();
        }
        "#,
        "1",
    );
}

#[test]
fn generic_trait_impl_unsatisfied_impl_bound() {
    assert_error!(
        r#"
        trait Tr {
            fn f(self);
        }

        trait Tr2 {
            fn f2(self);
        }

        struct A<T>(T);


        impl<T: Tr> Tr2 for A<T> {
            fn f2(self) {
                self.0.f();
            }
        }

        struct S;

        fn main() {
            A(S).f2();
        }
        "#,
        @"
    Error: no method `f2` found for struct `crate::A<crate::S>` in the current scope
        ╭─[ main.rs:21:10 ]
        │
     21 │     A(S).f2();
        │          ─┬
        │           ╰── unresolved name
        │
        ├─[ main.rs:21:10 ]
        │
     13 │     fn f2(self) {
        │        ─┬
        │         ╰── method `f2` from trait `crate::Tr2` is unavailable: the trait bound `crate::S: crate::Tr` is not satisfied
        │
        ├─[ main.rs:21:10 ]
        │
     12 │ impl<T: Tr> Tr2 for A<T> {
        │      ──┬──
        │        ╰──── trait bound introduced here
    ────╯
    "
    );
}

#[test]
fn generic_method_uses_trait_bound_referencing_impl_param() {
    assert_output(
        r#"
        trait Tr {
            fn f(self);
        }
        struct A<T>(T);
        impl<T> A<T> {
            fn x(self, value: T)
            where
                T: Tr,
            {
                value.f();
            }
        }

        struct S;
        impl Tr for S {
            fn f(self) {
                println!("{}", 1);
            }
        }
        fn main() {
            A(S).x(S);
        }
        "#,
        "1",
    );
}

#[test]
fn generic_method_unsatisfied_trait_bound_referencing_impl_param() {
    assert_error!(
        r#"
        trait Tr {
            fn f(self);
        }
        struct A<T>(T);
        impl<T> A<T> {
            fn x(self, value: T)
            where
                T: Tr,
            {
                value.f();
            }
        }

        struct S;
        fn main() {
            A(S).x(S);
        }
        "#,
        @"
    Error: no method `x` found for struct `crate::A<crate::S>` in the current scope
        ╭─[ main.rs:16:10 ]
        │
     16 │     A(S).x(S);
        │          ┬
        │          ╰── unresolved name
        │
        ├─[ main.rs:16:10 ]
        │
      6 │     fn x(self, value: T)
        │        ┬
        │        ╰── method `x` is unavailable: the trait bound `crate::S: crate::Tr` is not satisfied
        │
      8 │         T: Tr,
        │         ──┬──
        │           ╰──── trait bound introduced here
    ────╯
    "
    );
}

#[test]
fn generic_method_called_even_though_another_method_has_unsatisfied_bound() {
    assert_output(
        r#"
        trait Tr {
            fn f(self);
        }
        struct A<T>(T);
        impl<T> A<T> {
            fn x(self, value: T)
            where
                T: Tr,
            {
                value.f();
            }

            fn y(self) {
                println!("{}", 2);
            }
        }

        struct S;
        fn main() {
            A(S).y();
        }
        "#,
        "2",
    );
}
