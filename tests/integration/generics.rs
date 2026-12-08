use crate::{assert_error, runner::assert_output};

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
            if value.is_odd() { 5 } else { 0 }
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
            if a == b { 5 } else { 0 }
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
            if a == b { 5 } else { 0 }
        }

        fn main() {
            println!("{}", equalness(1, true));
        }
        "#,
        rustc: [
            "mismatched types",
            "expected integer, found `bool`",
        ],
        @r#"
    Error: type mismatch: expected `{integer}`, provided `bool`
       ╭─[ main.rs:6:33 ]
       │
     6 │     println!("{}", equalness(1, true));
       │                                 ──┬─
       │                                   ╰─── type mismatch
    ───╯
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
        rustc: [
            "type annotations needed",
            "cannot infer type of the type parameter `T` declared on the function `x`",
        ],
        @"
    Error: type annotations needed: cannot infer generic parameter `T` of function `x`
       ╭─[ main.rs:4:5 ]
       │
     4 │     x();
       │     ┬
       │     ╰── consider specifying the generic argument `T`
       │
       ├─[ main.rs:4:5 ]
       │
     1 │ fn x<T>() {}
       │      ┬
       │      ╰── generic parameter defined here
    ───╯
    "
    );
}

#[test]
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
        rustc: "the trait bound `S: Clone` is not satisfied",
        @"
    Error: the trait bound `crate::S: core::clone::Clone` is not satisfied
       ╭─[ main.rs:4:5 ]
       │
     4 │     x(S);
       │     ┬
       │     ╰── trait bound not satisfied
       │
       ├─[ main.rs:4:5 ]
       │
     1 │ fn x<T: Clone>(value: T) {}
       │         ──┬──
       │           ╰──── required by this bound in function `x`
    ───╯
    "
    );
}

#[test]
fn generic_fn_unsatisfied_bound_in_where() {
    assert_error!(
        r#"
        fn x<T>(value: T)
        where
            T: Clone,
        {
        }
        struct S;
        fn main() {
            x(S);
        }
        "#,
        rustc: "the trait bound `S: Clone` is not satisfied",
        @"
    Error: the trait bound `crate::S: core::clone::Clone` is not satisfied
       ╭─[ main.rs:8:5 ]
       │
     8 │     x(S);
       │     ┬
       │     ╰── trait bound not satisfied
       │
       ├─[ main.rs:8:5 ]
       │
     3 │     T: Clone,
       │        ──┬──
       │          ╰──── required by this bound in function `x`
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
                if value.is_odd() { 5 } else { 0 }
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
        #[derive(Debug)]
        struct S<T> {
            value: T,
        }

        impl<T> S<T> {
            fn new(value: T) -> Self {
                Self { value }
            }
        }

        fn main() {
            println!("{:?}", S::new(1));
        }
        "#,
        "S { value: 1 }",
    );
}

#[test]
fn generic_enum_variant_doesnt_conflict_with_param() {
    assert_output(
        r#"
        #[derive(Debug)]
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
            println!("{:?}", E::new(1));
            println!("{:?}", E::T(2));
            println!("{:?}", E::<u32>::U);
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
            if value.is_odd() { value } else { T::first() }
        }

        fn main() {
            println!("{:?}", oddness(3_u32));
            println!("{:?}", oddness(2_u32));
            println!("{:?}", oddness(()));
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
        rustc: "the trait bound `S: Tr` is not satisfied",
        @"
    Error: the trait bound `crate::S: crate::Tr` is not satisfied
        ╭─[ main.rs:13:5 ]
        │
     13 │     A.x(S);
        │     ───┬──
        │        ╰──── trait bound not satisfied
        │
        ├─[ main.rs:13:5 ]
        │
      6 │     fn x<T: Tr>(self, value: T) {
        │             ─┬
        │              ╰── required by this bound in function `x`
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
        rustc: "the method `x` exists for struct `A<S>`, but its trait bounds were not satisfied",
        @"
    Error: the method `x` exists for struct `crate::A<crate::S>`, but its trait bounds were not satisfied
        ╭─[ main.rs:13:10 ]
        │
     13 │     A(S).x();
        │          ┬
        │          ╰── method cannot be called due to unsatisfied trait bounds
        │
        ├─[ main.rs:13:10 ]
        │
      6 │     fn x(self) {
        │        ┬
        │        ╰── method `x` is unavailable:
        │        │
        │        ╰── the trait bound `crate::S: crate::Tr` is not satisfied
        │
        ├─[ main.rs:13:10 ]
        │
      5 │ impl<T: Tr> A<T> {
        │         ─┬
        │          ╰── trait bound introduced here
      6 │     fn x(self) {
        │        ┬
        │        ╰── trait `crate::Tr` is not implemented for struct `crate::S`
        │        │
        │        ╰── method `x` is unavailable: this method can be called on a value of type `crate::A<T>`, not `&crate::A<crate::S>`
        │        │
        │        ╰── method `x` is unavailable: this method can be called on a value of type `crate::A<T>`, not `&mut crate::A<crate::S>`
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
        rustc: "the method `f2` exists for struct `A<S>`, but its trait bounds were not satisfied",
        @"
    Error: the method `f2` exists for struct `crate::A<crate::S>`, but its trait bounds were not satisfied
        ╭─[ main.rs:20:10 ]
        │
     20 │     A(S).f2();
        │          ─┬
        │           ╰── method cannot be called due to unsatisfied trait bounds
        │
        ├─[ main.rs:20:10 ]
        │
     12 │     fn f2(self) {
        │        ─┬
        │         ╰── method `f2` from trait `crate::Tr2` is unavailable:
        │         │
        │         ╰── the trait bound `crate::S: crate::Tr` is not satisfied
        │
        ├─[ main.rs:20:10 ]
        │
     11 │ impl<T: Tr> Tr2 for A<T> {
        │         ─┬
        │          ╰── trait bound introduced here
     12 │     fn f2(self) {
        │        ─┬
        │         ╰── trait `crate::Tr` is not implemented for struct `crate::S`
        │         │
        │         ╰── method `f2` from trait `crate::Tr2` is unavailable: this method can be called on a value of type `crate::A<T>`, not `&crate::A<crate::S>`
        │         │
        │         ╰── method `f2` from trait `crate::Tr2` is unavailable: this method can be called on a value of type `crate::A<T>`, not `&mut crate::A<crate::S>`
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
        rustc: "the trait bound `S: Tr` is not satisfied",
        @"
    Error: the method `x` exists for struct `crate::A<crate::S>`, but its trait bounds were not satisfied
        ╭─[ main.rs:16:10 ]
        │
     16 │     A(S).x(S);
        │          ┬
        │          ╰── method cannot be called due to unsatisfied trait bounds
        │
        ├─[ main.rs:16:10 ]
        │
      6 │     fn x(self, value: T)
        │        ┬
        │        ╰── method `x` is unavailable:
        │        │
        │        ╰── the trait bound `crate::S: crate::Tr` is not satisfied
        │
      8 │         T: Tr,
        │            ─┬
        │             ╰── trait bound introduced here
        │
        ├─[ main.rs:16:10 ]
        │
      6 │     fn x(self, value: T)
        │        ┬
        │        ╰── trait `crate::Tr` is not implemented for struct `crate::S`
        │        │
        │        ╰── method `x` is unavailable: this method can be called on a value of type `crate::A<T>`, not `&crate::A<crate::S>`
        │        │
        │        ╰── method `x` is unavailable: this method can be called on a value of type `crate::A<T>`, not `&mut crate::A<crate::S>`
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

#[test]
fn generic_fn_turbofish() {
    assert_output(
        r#"
        trait Tr1 {
            fn f1(self) -> u32;
        }
        fn f2<T: Tr1>(value: T) -> u32 {
            value.f1() * 2u32
        }

        struct S(u32);
        impl Tr1 for S {
            fn f1(self) -> u32 {
                self.0
            }
        }

        fn main() {
            println!("{}", f2(S(3)));
            println!("{}", f2::<S>(S(3)));
            //println!("{}", f2::<_>(S(3)));
        }
        "#,
        "
        6
        6
        ",
    );
}

#[test]
fn generic_struct_value_turbofish() {
    assert_output(
        r#"
        #[derive(Debug)]
        struct S<T>(T);
        #[derive(Debug)]
        struct S2<T> {
            value: T,
        }

        fn main() {
            println!("{:?}", S::<()>(()));
            println!("{:?}", S::<u32>(1));
            println!("{:?}", S2::<()> { value: () });
            println!("{:?}", S2::<u32> { value: 1 });
        }
        "#,
        "
        S(())
        S(1)
        S2 { value: () }
        S2 { value: 1 }
        ",
    );
}

#[test]
fn generic_enum_value_turbofish() {
    assert_output(
        r#"
        #[derive(Debug)]
        enum E<T> {
            T(T),
            U,
            V { f: u32 },
        }

        fn main() {
            println!("{:?}", E::<()>::T(()));
            println!("{:?}", E::<u32>::T(1));
            println!("{:?}", E::<()>::U);
            println!("{:?}", E::<u32>::U);
            println!("{:?}", E::<()>::V { f: 2 });
            println!("{:?}", E::<u32>::V { f: 2 });

            println!("{:?}", E::T::<()>(()));
            println!("{:?}", E::T::<u32>(1));
            println!("{:?}", E::U::<()>);
            println!("{:?}", E::U::<u32>);
            println!("{:?}", E::V::<()> { f: 2 });
            println!("{:?}", E::V::<u32> { f: 2 });
        }
        "#,
        "
        T(())
        T(1)
        U
        U
        V { f: 2 }
        V { f: 2 }
        T(())
        T(1)
        U
        U
        V { f: 2 }
        V { f: 2 }
        ",
    );
}

#[test]
fn generic_method_turbofish() {
    assert_output(
        r#"
        struct S(u32);
        trait Tr {
            fn f(self) -> u32;
        }
        impl Tr for u32 {
            fn f(self) -> u32 {
                self * 2u32
            }
        }
        impl Tr for () {
            fn f(self) -> u32 {
                0
            }
        }
        impl S {
            fn g<T: Tr>(self, value: T) -> u32 {
                self.0 + value.f()
            }
        }

        fn main() {
            println!("{}", S(1).g(2u32));
            println!("{}", S(1).g(()));

            println!("{}", S(1).g::<u32>(2u32));
            println!("{}", S(1).g::<()>(()));

            println!("{}", S::g::<u32>(S(1), 2u32));
            println!("{}", S::g::<()>(S(1), ()));
        }
        "#,
        "
        5
        1
        5
        1
        5
        1
        ",
    );
}

#[test]
fn turbofish_on_self_type_not_allowed() {
    assert_error!(
        r#"
        struct S<T>(T);
        impl<T> S<T> {
            fn f(self) {
                let x = Self::<()>(());
            }
        }

        fn main() {
            S(1).f();
        }
        "#,
        rustc: "type arguments are not allowed on self constructor",
        @"
    Error: type arguments are not allowed on `Self` constructor
       ╭─[ main.rs:4:21 ]
       │
     4 │         let x = Self::<()>(());
       │                     ───┬──
       │                        ╰──── not allowed on `Self` constructor
    ───╯
    "
    );
}

#[test]
fn struct_default_generic_param() {
    assert_output(
        r#"
        #[derive(Debug)]
        struct S<T = u32>(T);

        impl<T> S<T> {
            fn new(value: T) -> S<T> {
                S(value)
            }

            fn new_default(value: T) -> S {
                S(42)
            }
        }

        fn main() {
            println!("{:?}", S(1));
            println!("{:?}", S(1.5));

            println!("{:?}", S::new(1));
            println!("{:?}", S::new(1.5));

            let x: S = S::new(1);
            // TODO: support syn::Type::Infer
            //let x: S<_> = S::new(1.5);
            let x: S<f32> = S::new(1.5);

            println!("{:?}", S::new_default(1));
            println!("{:?}", S::new_default(1.5));
        }
        "#,
        r#"
        S(1)
        S(1.5)
        S(1)
        S(1.5)
        S(42)
        S(42)
        "#,
    );
}

#[test]
fn struct_default_generic_param_mismatch() {
    assert_error!(
        r#"
        struct S<T = u32>(T);

        impl<T> S<T> {
            fn new(value: T) -> S<T> {
                S(value)
            }
        }

        fn main() {
            let x: S = S::new(1.5);
        }
        "#,
        rustc: [
            "mismatched types",
            "expected `u32`, found floating-point number",
        ],
        @"
    Error: type mismatch: expected `crate::S<u32>`, provided `crate::S<{float}>`
        ╭─[ main.rs:10:16 ]
        │
     10 │     let x: S = S::new(1.5);
        │            ┬   ─────┬─────
        │            │        ╰─────── expected `u32`, provided `{float}`
        │            │
        │            ╰──────────────── expected due to this
    ────╯
    "
    );
}

#[test]
fn struct_default_generic_param_no_arg() {
    assert_output(
        r#"
        #[derive(Debug)]
        struct S<T = u32>(Option<T>);

        impl<T> S<T> {
            fn new() -> S<T> {
                S(None)
            }
        }
        impl S {
            fn new2() -> S {
                S(None)
            }
        }

        fn main() {
            println!("{:?}", S(Some(1)));
            println!("{:?}", S(Some(1.5)));

            println!("{:?}", S::new2());
            let x: S = S::new();
            let x: S<f32> = S::new();
        }
        "#,
        r#"
        S(Some(1))
        S(Some(1.5))
        S(None)
        "#,
    );
}

#[test]
fn struct_default_generic_param_cannot_infer_none() {
    assert_error!(
        r#"
        #[derive(Debug)]
        struct S<T = u32>(Option<T>);

        fn main() {
            println!("{:?}", S(None));
        }
        "#,
        rustc: [
            "type annotations needed",
            "cannot infer type of the type parameter `T` declared on the struct `S`",
        ],
        @r#"
    Error: type annotations needed: cannot infer generic parameter `T` of function `S`
       ╭─[ main.rs:5:22 ]
       │
     5 │     println!("{:?}", S(None));
       │                      ┬
       │                      ╰── consider specifying the generic argument `T`
       │
       ├─[ main.rs:5:22 ]
       │
     2 │ struct S<T = u32>(Option<T>);
       │          ┬
       │          ╰── generic parameter defined here
    ───╯
    "#
    );
}

#[test]
fn struct_default_generic_param_cannot_infer_new() {
    assert_error!(
        r#"
        #[derive(Debug)]
        struct S<T = u32>(Option<T>);

        impl<T> S<T> {
            fn new() -> S<T> {
                S(None)
            }
        }

        fn main() {
            println!("{:?}", S::new());
        }
        "#,
        rustc: [
            "type annotations needed",
            "cannot infer type of the type parameter `T` declared on the struct `S`",
        ],
        @r#"
    Error: type annotations needed: cannot infer generic parameter `T` of function `new`
        ╭─[ main.rs:11:22 ]
        │
     11 │     println!("{:?}", S::new());
        │                      ───┬──
        │                         ╰──── consider specifying the generic argument `T`
        │
        ├─[ main.rs:11:22 ]
        │
      4 │ impl<T> S<T> {
        │      ┬
        │      ╰── generic parameter defined here
    ────╯
    "#
    );
}

#[test]
fn struct_default_in_struct_field() {
    assert_output(
        r#"
        #[derive(Debug)]
        struct S<T = u32>(Option<T>);

        impl<T> S<T> {
            fn new() -> S<T> {
                S(None)
            }
        }

        #[derive(Debug)]
        struct S2 {
            f: S,
        }

        impl S2 {
            fn new() -> S2 {
                S2 { f: S::new() }
            }
        }

        fn main() {
            println!("{:?}", S2::new());
        }
        "#,
        r#"
        S2 { f: S(None) }
        "#,
    );
}

#[test]
fn generic_not_allowed_on_primitive() {
    assert_error!(
        r#"
        fn main() {
            let x: u32<i32> = 0;
        }
        "#,
        rustc: "type arguments are not allowed on builtin type `u32`",
        @"
    Error: type arguments are not allowed on primitive type `u32`
       ╭─[ main.rs:2:15 ]
       │
     2 │     let x: u32<i32> = 0;
       │               ──┬──
       │                 ╰──── not allowed
    ───╯
    "
    );
}

#[test]
fn generic_not_allowed_on_module() {
    assert_error!(
        r#"
        mod m {
            pub fn f() {}
        }
        fn main() {
            m::<u32>::f();
        }
        "#,
        rustc: "type arguments are not allowed on module `m`",
        @"
    Error: type arguments are not allowed on module `crate::m`
       ╭─[ main.rs:5:6 ]
       │
     5 │     m::<u32>::f();
       │      ───┬───
       │         ╰───── not allowed
    ───╯
    "
    );
}

#[test]
fn generic_not_allowed_on_crate() {
    assert_error!(
        r#"
        fn f() {}
        fn main() {
            crate::<u32>::f();
        }
        "#,
        rustc: "type arguments are not allowed on module `main`",
        @"
    Error: expected identifier
       ╭─[ main.rs:3:12 ]
       │
     3 │     crate::<u32>::f();
       │            ┬
       │            ╰── invalid syntax
    ───╯
    "
    );
}

#[test]
fn generic_not_allowed_on_self_module() {
    assert_error!(
        r#"
        fn f() {}
        fn main() {
            self::<u32>::f();
        }
        "#,
        rustc: "type arguments are not allowed on module `main`",
        @"
    Error: expected identifier
       ╭─[ main.rs:3:11 ]
       │
     3 │     self::<u32>::f();
       │           ┬
       │           ╰── invalid syntax
    ───╯
    "
    );
}

#[test]
fn generic_not_allowed_on_self_value() {
    assert_error!(
        r#"
        struct S<T>(T);
        impl<T> S<T> {
            fn f(&self) {
                self::<T>;
            }
        }
        "#,
        rustc: "type arguments are not allowed on local variable",
        @"
    Error: expected identifier
       ╭─[ main.rs:4:15 ]
       │
     4 │         self::<T>;
       │               ┬
       │               ╰── invalid syntax
    ───╯
    "
    );
}

#[test]
fn generic_not_allowed_on_self_type() {
    assert_error!(
        r#"
        struct S<T>(T);
        impl<T> S<T> {
            fn f() -> Self<u32> {
                S(1)
            }
        }
        fn main() {
            S::f();
        }
        "#,
        rustc: "type arguments are not allowed on self type",
        @"
    Error: cannot find `f` in `crate::S`
       ╭─[ main.rs:8:8 ]
       │
     8 │     S::f();
       │        ┬
       │        ╰── not found
       │
       ├─[ main.rs:8:8 ]
       │
     3 │     fn f() -> Self<u32> {
       │        ┬          ──┬──
       │        ╰───────────────── method `f` is unavailable:
       │                     │
       │                     ╰──── type arguments are not allowed on `Self` constructor
    ───╯
    "
    );
}

#[test]
fn struct_too_few_generics() {
    assert_error!(
        r#"
        struct S<T1, T2>(T1, T2);
        fn x() -> Option<S<u32>> {
            None
        }
        fn main() {
            x();
        }
        "#,
        rustc: "struct takes 2 generic arguments but 1 generic argument was supplied",
        @"
    Error: expected 2 parameters, provided 1
       ╭─[ main.rs:2:19 ]
       │
     2 │ fn x() -> Option<S<u32>> {
       │                   ──┬──
       │                     ╰──── invalid number of generic arguments
    ───╯
    "
    );
}

#[test]
fn struct_too_many_generics() {
    assert_error!(
        r#"
        struct S<T>(T);
        fn x() -> Option<S<u32, u32>> {
            None
        }
        fn main() {
            x();
        }
        "#,
        rustc: "struct takes 1 generic argument but 2 generic arguments were supplied",
        @"
    Error: expected 1 parameter, provided 2
       ╭─[ main.rs:2:19 ]
       │
     2 │ fn x() -> Option<S<u32, u32>> {
       │                   ─────┬────
       │                        ╰────── invalid number of generic arguments
    ───╯
    "
    );
}

#[test]
fn fn_too_few_generics() {
    assert_error!(
        r#"
        fn f<T1, T2>() {}
        fn main() {
            f::<u32>();
        }
        "#,
        rustc: "function takes 2 generic arguments but 1 generic argument was supplied",
        @"
    Error: expected 2 parameters, provided 1
       ╭─[ main.rs:3:6 ]
       │
     3 │     f::<u32>();
       │      ───┬───
       │         ╰───── invalid number of generic arguments
    ───╯
    "
    );
}

#[test]
fn fn_too_many_generics() {
    assert_error!(
        r#"
        fn f<T>() {}
        fn main() {
            f::<u32, u32>();
        }
        "#,
        rustc: "function takes 1 generic argument but 2 generic arguments were supplied",
        @"
    Error: expected 1 parameter, provided 2
       ╭─[ main.rs:3:6 ]
       │
     3 │     f::<u32, u32>();
       │      ──────┬─────
       │            ╰─────── invalid number of generic arguments
    ───╯
    "
    );
}

#[test]
fn struct_missing_generics() {
    assert_error!(
        r#"
        struct S<T1>(T1);
        fn x() -> Option<S> {
            None
        }
        fn main() {
            x();
        }
        "#,
        @"
    Error: missing generics for struct `S`
       ╭─[ main.rs:2:18 ]
       │
     2 │ fn x() -> Option<S> {
       │                  ┬
       │                  ╰── expected 1 generic argument
    ───╯
    "
    );
}

#[test]
fn associated_const_in_generic_inherent_impl() {
    assert_output(
        r#"
        struct S<T>(T);
        impl<T> S<T> {
            const N: u32 = 5;
        }
        fn main() {
            println!("{}", S::<u32>::N);
            println!("{}", S::<bool>::N);
        }
        "#,
        "
        5
        5
        ",
    );
}

#[test]
fn associated_const_in_generic_trait_impl() {
    assert_output(
        r#"
        trait Tr {
            const N: u32;
        }
        struct S<T>(T);
        impl<T> Tr for S<T> {
            const N: u32 = 7;
        }
        fn main() {
            println!("{}", <S<u32> as Tr>::N);
        }
        "#,
        "7",
    );
}

// Two generic associated functions in one impl block: resolving either one's bounds has to
// pick the matching item rather than the first.
#[test]
fn two_generic_functions_in_one_impl() {
    assert_output(
        r#"
        struct S;
        impl S {
            fn a<T>(x: T) -> T {
                x
            }
            fn b<U>(x: U) -> U {
                x
            }
        }
        fn main() {
            println!("{}", S::a(1));
            println!("{}", S::b(2_u64));
        }
        "#,
        "
        1
        2
        ",
    );
}

#[test]
fn copy_bound_satisfied_by_unit() {
    assert_output(
        r#"
        fn f<T: Copy>(x: T) -> T {
            x
        }
        fn main() {
            println!("{:?}", f(()));
            // A bare literal cannot satisfy the bound: it is checked before the integer
            // type falls back to `i32`.
            println!("{:?}", f(1_u32));
        }
        "#,
        "
        ()
        1
        ",
    );
}

// `impl<T> Tr<T> for S<T>` forces one parameter to be inferred twice from the same query;
// asking for `S<u32>: Tr<bool>` makes the two answers disagree.
#[test]
fn generic_impl_conflicting_inference() {
    assert_error!(
        r#"
        trait Tr<X> {
            fn f(&self);
        }
        struct S<T>(T);
        impl<T> Tr<T> for S<T> {
            fn f(&self) {}
        }
        fn g<A: Tr<bool>>(a: A) {
            a.f();
        }
        fn main() {
            g(S(1_u32));
        }
        "#,
        rustc: "the trait bound `S<u32>: Tr<bool>` is not satisfied",
        @"
    Error: the trait bound `crate::S<u32>: crate::Tr<bool>` is not satisfied
        ╭─[ main.rs:12:5 ]
        │
     12 │     g(S(1_u32));
        │     ┬
        │     ╰── trait bound not satisfied
        │
        ├─[ main.rs:12:5 ]
        │
      8 │ fn g<A: Tr<bool>>(a: A) {
        │         ────┬───
        │             ╰───── required by this bound in function `g`
        │
        ├─[ main.rs:12:5 ]
        │
      5 │ impl<T> Tr<T> for S<T> {
        │ ──┬─
        │   ╰─── `crate::S<u32>` implements `crate::Tr<u32>`
    ────╯
    "
    );
}

#[test]
fn struct_partially_defaulted_generic_params() {
    assert_output(
        r#"
        struct S<A, B = u32>(A, B);

        fn main() {
            let s = S::<u8>(1, 2);
            println!("{}", s.0);
            println!("{}", s.1);
        }
        "#,
        "
        1
        2
        ",
    );
}

#[test]
fn struct_partially_defaulted_too_few_generics() {
    assert_error!(
        r#"
        struct S<A, B = u32>(A, B);

        #[rustfmt::skip]
        fn x() -> S<> {
            S(1u8, 2)
        }

        fn main() {
            println!("{}", x().0);
        }
        "#,
        rustc: "struct takes at least 1 generic argument but 0 generic arguments were supplied",
        @"
    Error: missing generics for struct `S`
       ╭─[ main.rs:4:11 ]
       │
     4 │ fn x() -> S<> {
       │           ─┬─
       │            ╰─── expected from 1 to 2 generic arguments
    ───╯
    "
    );
}

#[test]
fn struct_partially_defaulted_too_many_generics() {
    assert_error!(
        r#"
        struct S<A, B = u32>(A, B);

        fn main() {
            let s = S::<u8, u32, u64>(1, 2);
        }
        "#,
        rustc: "struct takes at most 2 generic arguments but 3 generic arguments were supplied",
        @"
    Error: expected from 1 to 2 parameters, provided 3
       ╭─[ main.rs:4:14 ]
       │
     4 │     let s = S::<u8, u32, u64>(1, 2);
       │              ────────┬───────
       │                      ╰───────── invalid number of generic arguments
    ───╯
    "
    );
}

// A method call's turbofish used to be parsed and then dropped, so a type parameter that
// only the turbofish could pin down was reported as uninferrable. The equivalent
// associated-function call `S::get::<u32>()` always worked.
#[test]
fn generic_method_turbofish_binds_type_param() {
    assert_output(
        r#"
        trait Named {
            fn name() -> u32;
        }

        impl Named for u32 {
            fn name() -> u32 {
                7
            }
        }

        struct S;

        impl S {
            fn get<T: Named>(&self) -> u32 {
                T::name()
            }
        }

        fn main() {
            let s = S;
            println!("{}", s.get::<u32>());
        }
        "#,
        "7",
    );
}

#[test]
fn generic_method_turbofish_infer_placeholder() {
    assert_output(
        r#"
        struct S;

        impl S {
            fn get<T>(&self, v: T) -> T {
                v
            }
        }

        fn main() {
            let s = S;
            println!("{}", s.get::<_>(5u32));
        }
        "#,
        "5",
    );
}

#[test]
fn generic_method_turbofish_unsatisfied_bound() {
    assert_error!(
        r#"
        trait Named {
            fn name() -> u32;
        }

        struct S;

        impl S {
            fn get<T: Named>(&self) -> u32 {
                T::name()
            }
        }

        fn main() {
            let s = S;
            println!("{}", s.get::<u32>());
        }
        "#,
        rustc: "the trait bound `u32: Named` is not satisfied",
        @r#"
    Error: the trait bound `u32: crate::Named` is not satisfied
        ╭─[ main.rs:15:22 ]
        │
     15 │     println!("{}", s.get::<u32>());
        │                      ─┬─
        │                       ╰─── unsatisfied trait bound
        │
        ├─[ main.rs:15:22 ]
        │
      8 │     fn get<T: Named>(&self) -> u32 {
        │               ──┬──
        │                 ╰──── trait bound introduced here
        │
     15 │     println!("{}", s.get::<u32>());
        │                      ─┬─
        │                       ╰─── trait `crate::Named` is not implemented for primitive type `u32`
    ────╯
    "#
    );
}

// Empty turbofish is the same as no turbofish.
#[test]
fn generic_method_empty_turbofish() {
    assert_output(
        r#"
        struct S;

        impl S {
            fn get<T>(&self, v: T) -> T {
                v
            }
        }

        #[rustfmt::skip]
        fn main() {
            let s = S;
            println!("{}", s.get::<>(5u32));
        }
        "#,
        "5",
    );
}

#[test]
fn generic_call_with_satisfied_bound_on_param() {
    assert_output(
        r#"
        struct S<T>(T);

        trait Tr {
            fn f2(self);
        }

        impl<T: core::fmt::Display> Tr for S<T> {
            fn f2(self) {
                println!("{}", self.0);
            }
        }

        fn f1<T: core::fmt::Display>(value: T) {
            S(value).f2();
        }

        fn main() {
            f1(10);
        }
        "#,
        "10",
    );
}

#[test]
fn generic_call_with_unsatisfied_bound_on_param() {
    assert_error!(
        r#"
        struct S<T>(T);

        trait Tr {
            fn f2(self);
        }

        fn f1<T>(value: T) {
            S(value).f2();
        }

        fn main() {
            f1(10);
        }
        "#,
        rustc: "no method named `f2` found for struct `S<T>` in the current scope",
        @"
    Error: no method `f2` found for struct `crate::S<T>` in the current scope
       ╭─[ main.rs:8:14 ]
       │
     8 │     S(value).f2();
       │              ─┬
       │               ╰── unresolved name
    ───╯
    "
    );
}

#[test]
fn generic_call_with_satisfied_fn_bound_on_param() {
    assert_output(
        r#"
        struct S<T>(T);

        trait Tr {
            fn f2(self);
        }

        impl<T: core::fmt::Display> Tr for S<T> {
            fn f2(self) {
                println!("{}", self.0);
            }
        }

        fn f1<T: core::fmt::Display>(value: T) {
            f3(S(value));
        }

        fn f3<T: Tr>(value: T) {
            value.f2();
        }

        fn main() {
            f1(10);
        }
        "#,
        "10",
    );
}

#[test]
fn generic_call_with_unsatisfied_fn_bound_on_param() {
    assert_error!(
        r#"
        struct S<T>(T);

        trait Tr {
            fn f2(self);
        }

        fn f1<T>(value: T) {
            f3(S(value));
        }

        fn f3<T: Tr>(value: T) {
            value.f2();
        }

        fn main() {
            f1(10);
        }
        "#,
        rustc: "the trait bound `S<T>: Tr` is not satisfied",
        @"
    Error: the trait bound `crate::S<T>: crate::Tr` is not satisfied
        ╭─[ main.rs:8:5 ]
        │
      8 │     f3(S(value));
        │     ─┬
        │      ╰── trait bound not satisfied
        │
     11 │ fn f3<T: Tr>(value: T) {
        │          ─┬
        │           ╰── required by this bound in function `f3`
    ────╯
    "
    );
}

#[test]
fn impl_trait_argument() {
    assert_output(
        r#"
        trait Named {
            fn name(&self) -> u32;
        }

        struct A;
        struct B;

        impl Named for A {
            fn name(&self) -> u32 {
                1
            }
        }

        impl Named for B {
            fn name(&self) -> u32 {
                2
            }
        }

        fn show(value: impl Named) -> u32 {
            value.name()
        }

        fn show_ref(value: &impl Named) -> u32 {
            value.name()
        }

        fn show_both(first: impl Named, second: impl Named) -> u32 {
            first.name() * 10 + second.name()
        }

        fn main() {
            println!("{}", show(A));
            println!("{}", show(B));
            println!("{}", show_ref(&A));
            println!("{}", show_both(A, B));
        }
        "#,
        "
        1
        2
        1
        12
        ",
    );
}

/// A parameter whose type is a projection of another parameter (`<T as Tr>::A`) is not an
/// inference variable: the binding it introduces takes the projection as its type, and the
/// call site is what settles it.
#[test]
fn associated_type_parameter() {
    assert_output(
        r#"
        trait Carrier {
            type Item;
        }

        struct Wrapper;

        impl Carrier for Wrapper {
            type Item = u32;
        }

        fn take<T: Carrier>(item: <T as Carrier>::Item) -> <T as Carrier>::Item {
            item
        }

        fn main() {
            println!("{}", take::<Wrapper>(7));
        }
        "#,
        "7",
    );
}

/// A method offered by a bound is reached through the same autoref as any other: `&self`
/// is called on a value of the parameter's own type.
#[test]
fn bound_method_is_called_through_a_reference() {
    assert_output(
        r#"
        trait Counter {
            fn get(&self) -> u32;
            fn bump(&mut self);
        }

        struct Cell {
            value: u32,
        }

        impl Counter for Cell {
            fn get(&self) -> u32 {
                self.value
            }

            fn bump(&mut self) {
                self.value = self.value + 1;
            }
        }

        struct Holder<C> {
            inner: C,
        }

        impl<C: Counter> Holder<C> {
            fn show(&self) -> u32 {
                self.inner.get()
            }

            fn bump(&mut self) {
                self.inner.bump();
            }
        }

        fn main() {
            let mut holder = Holder {
                inner: Cell { value: 7 },
            };
            holder.bump();
            println!("{}", holder.show());
        }
        "#,
        "8",
    );
}

/// A type parameter is `Sized` unless its declaration opts out, so a slice cannot be what it
/// stands for -- not even behind a pointer, where the value itself never travels.
///
/// `references::pointer_type_is_inferred` is the same call with `?Sized` written in.
#[test]
fn type_parameter_is_implicitly_sized() {
    assert_error!(
        r#"
        fn id<T>(p: *const T) -> *const T {
            p
        }

        fn main() {
            let a = [1u32, 2, 3];
            let s = id(&a as &[u32] as *const [u32]);
            unsafe {
                let _ = &*s;
            }
        }
        "#,
        @"
    Error: the size for values of type `[u32]` cannot be known at compilation time
       ╭─[ main.rs:7:13 ]
       │
     7 │     let s = id(&a as &[u32] as *const [u32]);
       │             ─┬
       │              ╰── doesn't have a size known at compile-time
       │
       ├─[ main.rs:7:13 ]
       │
     1 │ fn id<T>(p: *const T) -> *const T {
       │       ┬
       │       ╰── required by this bound in function `id`
    ───╯
    "
    );
}

/// The trait a `?` bound names is resolved like any other path, and has to turn out to be
/// the one `Sized`: it is the implicit bound that the `?` withdraws.
#[test]
fn relaxed_bound_can_be_a_renamed_sized() {
    assert_output(
        r#"
        use core::marker::Sized as S;

        fn id<T: ?S>(p: *const T) -> *const T {
            p
        }

        fn main() {
            let a = [1u32, 2, 3];
            let s = id(&a as &[u32] as *const [u32]);
            unsafe {
                println!("{:?}", &*s);
            }
        }
        "#,
        "[1, 2, 3]",
    );
}

#[test]
fn relaxed_bound_on_another_trait() {
    assert_error!(
        r#"
        fn id<T: ?Copy>(p: *const T) -> *const T {
            p
        }

        fn main() {
            let x = 5u32;
            println!("{}", id(&x) as usize == 0);
        }
        "#,
        @"
    Error: bound modifier `?` can only be applied to `Sized`
       ╭─[ main.rs:1:10 ]
       │
     1 │ fn id<T: ?Copy>(p: *const T) -> *const T {
       │          ──┬──
       │            ╰──── not `Sized`
    ───╯
    "
    );
}

/// A `Sized` of one's own is not the `Sized` a `?` bound may name, and shadowing the real
/// one leaves `?Sized` with nothing it can mean.
#[test]
fn relaxed_bound_on_a_trait_named_sized() {
    assert_error!(
        r#"
        trait Sized {}

        fn id<T: ?Sized>(p: *const T) -> *const T {
            p
        }

        fn main() {
            let x = 5u32;
            println!("{}", id(&x) as usize == 0);
        }
        "#,
        @"
    Error: bound modifier `?` can only be applied to `Sized`
       ╭─[ main.rs:3:10 ]
       │
     3 │ fn id<T: ?Sized>(p: *const T) -> *const T {
       │          ───┬──
       │             ╰──── not `Sized`
    ───╯
    "
    );
}

#[test]
fn relaxed_bound_on_a_struct_named_sized() {
    assert_error!(
        r#"
        struct Sized;

        fn id<T: ?Sized>(p: *const T) -> *const T {
            p
        }

        fn main() {
            let x = 5u32;
            println!("{}", id(&x) as usize == 0);
        }
        "#,
        rustc: "expected trait, found struct `Sized`",
        @"
    Error: expected trait, provided struct `crate::Sized`
       ╭─[ main.rs:3:11 ]
       │
     3 │ fn id<T: ?Sized>(p: *const T) -> *const T {
       │           ──┬──
       │             ╰──── not a trait
    ───╯
    "
    );
}

/// `C: Carrier<Item = u32>` pins the projection, so the body can resolve
/// the return type of `get` instead of waiting for a call site to settle it.
#[test]
fn associated_type_equality_bound() {
    assert_output(
        r#"
        trait Carrier {
            type Item;
            fn get(&self) -> Self::Item;
        }

        struct Cell;

        impl Carrier for Cell {
            type Item = u32;

            fn get(&self) -> u32 {
                7
            }
        }

        fn show<C: Carrier<Item = u32>>(c: &C) -> u32 {
            c.get() + 1
        }

        fn main() {
            println!("{}", show(&Cell));
        }
        "#,
        "8",
    );
}

/// The same constraint written in a `where` clause, which is parsed by the same code.
#[test]
fn associated_type_equality_bound_in_where_clause() {
    assert_output(
        r#"
        trait Carrier {
            type Item;
            fn get(&self) -> Self::Item;
        }

        struct Cell;

        impl Carrier for Cell {
            type Item = u32;

            fn get(&self) -> u32 {
                7
            }
        }

        fn show<C>(c: &C) -> u32
        where
            C: Carrier<Item = u32>,
        {
            c.get() + 1
        }

        fn main() {
            println!("{}", show(&Cell));
        }
        "#,
        "8",
    );
}

/// `Item` is declared on the supertrait, so the constraint has to be keyed on `Base` rather
/// than on the trait the bound named.
#[test]
fn associated_type_equality_bound_from_supertrait() {
    assert_output(
        r#"
        trait Base {
            type Item;
        }

        trait Sub: Base {
            fn get(&self) -> Self::Item;
        }

        struct Cell;

        impl Base for Cell {
            type Item = u32;
        }

        impl Sub for Cell {
            fn get(&self) -> u32 {
                7
            }
        }

        fn show<C: Sub<Item = u32>>(c: &C) -> u32 {
            c.get() + 1
        }

        fn main() {
            println!("{}", show(&Cell));
        }
        "#,
        "8",
    );
}

/// An impl whose associated type disagrees with the constraint is reported at the call site.
#[test]
fn associated_type_equality_bound_mismatch() {
    assert_error!(
        r#"
        trait Carrier {
            type Item;
            fn get(&self) -> Self::Item;
        }

        struct Cell;

        impl Carrier for Cell {
            type Item = bool;

            fn get(&self) -> bool {
                true
            }
        }

        fn show<C: Carrier<Item = u32>>(c: &C) -> u32 {
            c.get()
        }

        fn main() {
            println!("{}", show(&Cell));
        }
        "#,
        rustc: "type mismatch resolving `<Cell as Carrier>::Item == u32`",
        @r#"
    Error: type mismatch resolving `<crate::Cell as crate::Carrier>::Item == u32`
        ╭─[ main.rs:21:20 ]
        │
     21 │     println!("{}", show(&Cell));
        │                    ──┬─
        │                      ╰─── expected `u32`, found `bool`
        │
        ├─[ main.rs:21:20 ]
        │
     16 │ fn show<C: Carrier<Item = u32>>(c: &C) -> u32 {
        │                    ──┬─
        │                      ╰─── required by this bound in function `show`
    ────╯
    "#
    );
}

/// A name no trait in the bound declares.
#[test]
fn unknown_associated_type_binding() {
    assert_error!(
        r#"
        trait Carrier {
            type Item;
        }

        fn show<C: Carrier<Nope = u32>>(_c: &C) {}

        fn main() {
            show(&1u32);
        }
        "#,
        rustc: "associated type `Nope` not found for `Carrier`",
        @"
    Error: associated type `Nope` not found in trait `crate::Carrier`
       ╭─[ main.rs:5:20 ]
       │
     5 │ fn show<C: Carrier<Nope = u32>>(_c: &C) {}
       │                    ──┬─
       │                      ╰─── associated type not found
    ───╯
    "
    );
}

/// A default can name an earlier parameter: `Pair<A>` is `Pair<A, A>`.
#[test]
fn default_param_names_earlier_param() {
    assert_output(
        r#"
        struct Pair<A, B = A>(A, B);
        fn second<A: Copy>(pair: &Pair<A>) -> A {
            pair.1
        }
        fn main() {
            println!("{}", second(&Pair(1u8, 2)));
        }
        "#,
        "
        2
        ",
    );
}

#[test]
fn default_left_out_where_an_item_names_itself() {
    assert_output(
        r#"
        extern crate alloc;

        use alloc::{boxed::Box, vec::Vec};

        struct Tree<T = u8> {
            value: T,
            children: Vec<Tree>,
        }

        enum List<T = u8> {
            Nil,
            Cons(T, Box<List>),
        }

        trait Combine<Rhs = Self> {
            fn combine(&self, other: &Rhs) -> u32;

            fn twice(&self, other: &Rhs) -> u32 {
                self.combine(other) * 2
            }
        }

        impl Combine for u32 {
            fn combine(&self, other: &u32) -> u32 {
                self + other
            }
        }

        struct Pair<A, B = A, const N: usize = 2> {
            first: A,
            second: B,
            items: [u8; N],
        }

        fn main() {
            let leaf: Tree = Tree {
                value: 1,
                children: Vec::new(),
            };
            let mut children = Vec::new();
            children.push(leaf);
            let tree: Tree<u32> = Tree { value: 2, children };
            let list: List = List::Cons(3, Box::new(List::Nil));
            let length = match list {
                List::Nil => 0,
                List::Cons(_, _) => 1,
            };
            let pair: Pair<u8> = Pair {
                first: 4,
                second: 5,
                items: [6, 7],
            };
            println!("{} {}", tree.value, tree.children[0].value);
            println!("{} {}", length, 1u32.twice(&2));
            println!("{} {} {}", pair.first, pair.second, pair.items.len());
        }
        "#,
        "
        2 1
        1 6
        4 5 2
        ",
    );
}
