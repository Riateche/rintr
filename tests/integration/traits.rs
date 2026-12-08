use crate::{assert_error, runner::assert_output};

#[test]
fn trait_impl() {
    assert_output(
        r#"
        #[derive(Debug)]
        enum X {
            A,
            B,
        }

        trait Print {
            fn print(self);
        }

        impl Print for X {
            fn print(self) {
                println!("{:?}", self);
            }
        }

        fn main() {
            X::A.print();
        }
        "#,
        "A",
    );
}

#[test]
fn trait_impl_not_in_scope() {
    assert_error!(
        r#"
        mod mod1 {
            pub trait Print {
                fn print(self, x: u32);
            }

            pub enum X {
                A,
                B,
            }

            impl Print for X {
                fn print(self, x: u32) {}
            }
        }

        use mod1::X;

        fn main() {
            X::A.print(2);
        }
        "#,
        rustc: "no method named `print` found for enum `X` in the current scope",
        @"
    Error: no method `print` found for enum `crate::mod1::X` in the current scope
        ╭─[ main.rs:19:10 ]
        │
     19 │     X::A.print(2);
        │          ──┬──
        │            ╰──── unresolved name
        │
        ├─[ main.rs:19:10 ]
        │
     12 │         fn print(self, x: u32) {}
        │            ──┬──
        │              ╰──── unavailable because trait `Print` is not in scope
        │              │
        │              ╰──── method `print` from trait `crate::mod1::Print` is unavailable: this method can be called on a value of type `crate::mod1::X`, not `&crate::mod1::X`
        │              │
        │              ╰──── method `print` from trait `crate::mod1::Print` is unavailable: this method can be called on a value of type `crate::mod1::X`, not `&mut crate::mod1::X`
    ────╯
    "
    );
}

#[test]
fn trait_impl_in_scope_as_underscore() {
    assert_output(
        r#"
        mod mod1 {
            #[derive(Debug)]
            pub enum X {
                A,
                B,
            }

            pub trait Print {
                fn print(self);
            }

            impl Print for X {
                fn print(self) {
                    println!("{:?}", self);
                }
            }
        }
        use mod1::{Print as _, X};

        fn main() {
            X::A.print();
        }
        "#,
        "A",
    );
}

#[test]
fn trait_impl_in_scope_as_underscore_reimport() {
    assert_output(
        r#"
        mod mod1 {
            #[derive(Debug)]
            pub enum X {
                A,
                B,
            }

            pub trait Print {
                fn print(self);
            }

            impl Print for X {
                fn print(self) {
                    println!("{:?}", self);
                }
            }
        }
        mod mod2 {
            pub use crate::mod1::{Print as _, X};
        }
        use mod2::*;

        fn main() {
            X::A.print();
        }
        "#,
        "A",
    );
}

#[test]
fn trait_impl_in_scope_from_glob_import() {
    assert_output(
        r#"
        mod mod1 {
            pub trait A: Sized {
                fn a(self);
            }
            pub struct S;
            impl A for S {
                fn a(self) {
                    println!("{}", 1);
                }
            }
        }

        mod mod2 {
            pub use crate::mod1::*;
        }

        use mod2::*;

        fn main() {
            S.a();
        }
        "#,
        "1",
    );
}

#[test]
fn trait_impl_in_scope_from_glob_import_of_underscore_import() {
    assert_output(
        r#"
        mod mod1 {
            pub trait A: Sized {
                fn a(self);
            }
            pub struct S;
            impl A for S {
                fn a(self) {
                    println!("{}", 1);
                }
            }
        }

        mod mod2 {
            pub use crate::mod1::A as _;
            pub use crate::mod1::*;
        }

        use mod2::*;

        pub enum A {}

        fn main() {
            S.a();
        }
        "#,
        "1",
    );
}

#[test]
#[ignore]
fn trait_glob_import_prevented_by_other_item_in_scope() {
    assert_error!(
        r#"
        mod mod1 {
            pub trait A: Sized {
                fn a(self);
            }
            pub struct S;
            impl A for S {
                fn a(self) {
                    println!("{}", 1);
                }
            }
        }

        mod mod2 {
            pub use crate::mod1::*;
        }

        use mod2::*;

        pub enum A {}

        fn main() {
            S.a();
        }
        "#,
        rustc: "no method named `a` found for struct `mod1::S` in the current scope",
        @""
    );
}

#[test]
fn generic_trait_impl() {
    assert_output(
        r#"
        #[derive(Debug)]
        enum X {
            A,
            B,
        }

        trait Print<T> {
            fn print(self, x: T);
        }

        impl Print<u32> for X {
            fn print(self, x: u32) {
                println!("{:?}", self);
                println!("{}", x);
            }
        }

        fn main() {
            X::A.print(2);
        }
        "#,
        "
        A
        2
        ",
    );
}

#[test]
fn custom_add_impl() {
    assert_output(
        r#"
        use core::ops::Add;

        #[derive(Debug)]
        struct S(u32);

        impl Add for S {
            type Output = S;
            fn add(self, other: S) -> S {
                S(self.0 + other.0)
            }
        }

        fn main() {
            println!("{:?}", S(2) + S(2));
        }
        "#,
        "S(4)",
    );
}

#[test]
fn custom_add_impl_dispatches_based_on_rhs_type() {
    assert_output(
        r#"
        use core::ops::Add;

        #[derive(Debug)]
        struct S(u32);

        impl Add for S {
            type Output = S;
            fn add(self, other: S) -> S {
                println!("{}", 10);
                S(self.0 + other.0)
            }
        }

        impl Add<u32> for S {
            type Output = S;
            fn add(self, other: u32) -> S {
                println!("{}", 20);
                S(self.0 + other)
            }
        }

        fn main() {
            println!("{:?}", S(2) + S(2));
            println!("{:?}", S(2) + 3u32);
        }
        "#,
        "
        10
        S(4)
        20
        S(5)
        ",
    );
}

#[test]
fn missing_trait_impl() {
    assert_error!(
        r#"
        enum X {
            A,
            B,
        }
        enum Y {
            C,
            D,
        }

        trait Print {
            fn print(self, x: T);
        }

        impl Print for X {
            fn print(self, x: u32) {
                println!("{}", self);
                println!("{}", x);
            }
        }

        fn main() {
            Y::C.print(2);
        }
        "#,
        rustc: "no method named `print` found for enum `Y` in the current scope",
        @"
    Error: no method `print` found for enum `crate::Y` in the current scope
        ╭─[ main.rs:22:10 ]
        │
     22 │     Y::C.print(2);
        │          ──┬──
        │            ╰──── unresolved name
    ────╯
    "
    );
}

#[test]
fn trait_method_wrong_argument() {
    assert_error!(
        r#"
        enum X {
            A,
            B,
        }

        trait Print {
            fn print(self);
        }

        impl Print for X {
            fn print(self) {
                println!("{}", self);
            }
        }

        fn main() {
            X::A.print(1);
        }
        "#,
        rustc: "this method takes 0 arguments but 1 argument was supplied",
        @"
    Error: invalid number of arguments: expected 0, provided 1
        ╭─[ main.rs:17:5 ]
        │
     17 │     X::A.print(1);
        │     ──────┬──────
        │           ╰──────── invalid number of arguments
    ────╯
    "
    );
}

#[test]
fn missing_add_impl() {
    assert_error!(
        r#"
        struct S(u32);
        fn main() {
            S(1) + S(2);
        }
        "#,
        rustc: "cannot add `S` to `S`",
        @"
    Error: cannot add `crate::S` to `crate::S`
       ╭─[ main.rs:3:10 ]
       │
     3 │     S(1) + S(2);
       │          ┬
       │          ╰── trait `core::ops::arith::Add<crate::S>` is not implemented for struct `crate::S`
    ───╯
    "
    );
}

#[test]
fn missing_add_impl_other_type() {
    assert_error!(
        r#"
        use core::ops::Add;

        struct S(u32);

        impl Add for S {
            type Output = S;
            fn add(self, other: S) -> S {
                println!("{}", 10);
                S(self.0 + other.0)
            }
        }
        fn main() {
            S(1) + S(2);
            S(1) + ();
        }
        "#,
        rustc: [
            "mismatched types",
            "expected `S`, found `()`",
        ],
        @"
    Error: type mismatch: expected `crate::S`, provided `()`
        ╭─[ main.rs:14:12 ]
        │
     14 │     S(1) + ();
        │            ─┬
        │             ╰── type mismatch
    ────╯
    "
    );
}

#[test]
fn trait_associated_const() {
    assert_output(
        r#"
        enum X {
            Y,
            Z,
        }

        trait A {
            const C: u32;
        }

        impl A for X {
            const C: u32 = 2;
        }

        fn main() {
            println!("{}", X::C);
            println!("{}", <X as A>::C);
        }
        "#,
        "
        2
        2
        ",
    );
}

#[test]
fn trait_impl_fully_qualified_call() {
    assert_output(
        r#"
        #[derive(Debug)]
        enum X {
            A,
            B,
            C,
        }

        trait Print {
            fn print(self);
        }

        impl Print for X {
            fn print(self) {
                println!("{:?}", self);
            }
        }

        fn main() {
            X::print(X::A);
            <X as Print>::print(X::B);
            <X>::print(X::C);
        }
        "#,
        "
        A
        B
        C
        ",
    );
}

#[test]
fn qself_not_trait() {
    assert_error!(
        r#"
        struct A;
        struct B;
        fn main() {
            <A as B>::a();
        }
        "#,
        rustc: "expected trait, found struct `B`",
        @"
    Error: expected trait, provided struct `crate::B`
       ╭─[ main.rs:4:11 ]
       │
     4 │     <A as B>::a();
       │           ┬
       │           ╰── not a trait
    ───╯
    "
    );
}

#[test]
fn qself_not_type() {
    assert_error!(
        r#"
        struct A;
        trait B {}
        fn main() {
            <B as A>::a();
        }
        "#,
        rustc: "expected a type, found a trait",
        @"
    Error: expected type, provided trait `crate::B`
       ╭─[ main.rs:4:6 ]
       │
     4 │     <B as A>::a();
       │      ┬
       │      ╰── not a type
    ───╯
    "
    );
}

#[test]
fn qself_invalid_leading_colon() {
    assert_error!(
        r#"
        struct A;
        trait B {
            fn a() {}
        }
        fn main() {
            <A as ::B>::a();
        }
        "#,
        rustc: "cannot find crate `B` in the list of imported crates",
        @"
    Error: could not find `B` in the list of imported crates
       ╭─[ main.rs:6:13 ]
       │
     6 │     <A as ::B>::a();
       │             ┬
       │             ╰── not found
    ───╯
    "
    );
}

#[test]
fn qself_invalid_method_name() {
    assert_error!(
        r#"
        struct A;
        trait B {
            fn f() {}
        }
        fn main() {
            <A as B>::g();
        }
        "#,
        rustc: "cannot find method or associated constant `g` in trait `B`",
        @"
    Error: cannot find `g` in trait `crate::B`
       ╭─[ main.rs:6:15 ]
       │
     6 │     <A as B>::g();
       │               ┬
       │               ╰── not found
    ───╯
    "
    );
}

#[test]
fn qself_trait_not_implemented() {
    assert_error!(
        r#"
        struct A;
        trait B {
            fn f() {}
        }
        fn main() {
            <A as B>::f();
        }
        "#,
        rustc: "the trait bound `A: B` is not satisfied",
        @"
    Error: trait `crate::B` is not implemented for struct `crate::A`
       ╭─[ main.rs:6:5 ]
       │
     6 │     <A as B>::f();
       │     ────┬───
       │         ╰───── missing trait implementation
    ───╯
    "
    );
}

#[test]
fn qself_non_generic_trait() {
    assert_output(
        r#"
        fn main() {
            let v = <u32 as Clone>::clone(&1);
            println!("{}", v);
        }
        "#,
        "1",
    );
}

#[test]
fn qself_generic_trait() {
    assert_output(
        r#"
        fn main() {
            let v = <u32 as core::ops::Add<u32>>::add(1, 2);
            println!("{}", v);
        }
        "#,
        "3",
    );
}

#[test]
fn trait_const_missing_impl() {
    assert_error!(
        r#"
        struct A;
        trait B {
            const C: u32;
        }
        fn main() {
            A::C;
        }
        "#,
        rustc: "no associated function or constant named `C` found for struct `A` in the current scope",
        @"
    Error: cannot find `C` in `crate::A`
       ╭─[ main.rs:6:8 ]
       │
     6 │     A::C;
       │        ┬
       │        ╰── not found
    ───╯
    "
    );
}

#[test]
fn trait_const_qself_missing_impl() {
    assert_error!(
        r#"
        struct A;
        trait B {
            const C: u32;
        }
        fn main() {
            <A as B>::C;
        }
        "#,
        rustc: "the trait bound `A: B` is not satisfied",
        @"
    Error: trait `crate::B` is not implemented for struct `crate::A`
       ╭─[ main.rs:6:5 ]
       │
     6 │     <A as B>::C;
       │     ────┬───
       │         ╰───── missing trait implementation
    ───╯
    "
    );
}

#[test]
fn trait_const_is_not_method() {
    assert_error!(
        r#"
        struct A;
        trait B {
            const C: u32;
        }
        impl B for A {
            const C: u32 = 1;
        }
        fn main() {
            A.C();
        }
        "#,
        rustc: "no method named `C` found for struct `A` in the current scope",
        @"
    Error: no method `C` found for struct `crate::A` in the current scope
       ╭─[ main.rs:9:7 ]
       │
     9 │     A.C();
       │       ┬
       │       ╰── unresolved name
       │
       ├─[ main.rs:9:7 ]
       │
     6 │     const C: u32 = 1;
       │           ┬
       │           ╰── associated const `C` from trait `crate::B` is unavailable: this is not a method
    ───╯
    "
    );
}

#[test]
fn trait_default_argument_self() {
    assert_output(
        r#"
        mod mod1 {
            pub trait Tr<X = Self> {
                fn x(value: X);
            }
        }

        struct S;
        impl mod1::Tr for S {
            fn x(value: S) {
                println!("{}", 1);
            }
        }
        impl mod1::Tr<()> for S {
            fn x(value: ()) {
                println!("{}", 2);
            }
        }

        fn main() {
            <S as mod1::Tr<S>>::x(S);
            <S as mod1::Tr<()>>::x(());
        }
        "#,
        "
        1
        2
        ",
    );
}

#[test]
fn trait_default_argument_in_trait_scope() {
    assert_output(
        r#"
        mod mod1 {
            pub struct D;
            pub trait Tr<X = D> {
                fn x(value: X);
            }
        }

        struct S;
        impl mod1::Tr for S {
            fn x(value: mod1::D) {
                println!("{}", 1);
            }
        }
        impl mod1::Tr<()> for S {
            fn x(value: ()) {
                println!("{}", 2);
            }
        }

        fn main() {
            <S as mod1::Tr<mod1::D>>::x(mod1::D);
            <S as mod1::Tr<()>>::x(());
        }
        "#,
        "
        1
        2
        ",
    );
}

#[test]
fn call_default_trait_fn() {
    assert_output(
        r#"
        struct S;

        trait Tr {
            fn f(&self) {
                println!("{}", 1);
            }
        }

        impl Tr for S {}

        fn main() {
            S.f();
        }
        "#,
        "1",
    );
}

#[test]
fn call_default_trait_associated_fn() {
    assert_output(
        r#"
        struct S;

        trait Tr {
            fn f() {
                println!("{}", 1);
            }
        }

        impl Tr for S {}

        fn main() {
            S::f();
        }
        "#,
        "1",
    );
}

#[test]
fn trait_const() {
    assert_output(
        r#"
        trait Tr {
            const C: u32;
        }
        struct S1;
        impl Tr for S1 {
            const C: u32 = 1;
        }
        struct S2;
        impl Tr for S2 {
            const C: u32 = 2;
        }
        impl Tr for () {
            const C: u32 = 3;
        }
        fn main() {
            println!("{}", S1::C);
            println!("{}", S2::C);
            println!("{}", <S1>::C);
            println!("{}", <S2>::C);
            println!("{}", <()>::C);
            println!("{}", <S1 as Tr>::C);
            println!("{}", <S2 as Tr>::C);
            println!("{}", <() as Tr>::C);
        }
        "#,
        "
        1
        2
        1
        2
        3
        1
        2
        3
        ",
    );
}

#[test]
fn trait_const_default() {
    assert_output(
        r#"
        trait Tr {
            const C: u32 = 0;
        }
        struct S1;
        impl Tr for S1 {
            const C: u32 = 1;
        }
        struct S2;
        impl Tr for S2 {}
        impl Tr for () {
            const C: u32 = 3;
        }
        fn main() {
            println!("{}", S1::C);
            println!("{}", S2::C);
            println!("{}", <S1>::C);
            println!("{}", <S2>::C);
            println!("{}", <()>::C);
            println!("{}", <S1 as Tr>::C);
            println!("{}", <S2 as Tr>::C);
            println!("{}", <() as Tr>::C);
        }
        "#,
        "
        1
        0
        1
        0
        3
        1
        0
        3
        ",
    );
}

#[test]
fn trait_const_default_with_self_type() {
    assert_output(
        r#"
        trait BaseTr {
            const VALUE: u32 = 0;
        }
        trait Tr: BaseTr {
            const C: u32 = Self::VALUE;
        }
        struct S1;
        impl S1 {
            const fn value2() -> u32 {
                1
            }
        }
        impl BaseTr for S1 {}
        impl Tr for S1 {
            const C: u32 = Self::value2();
        }
        struct S2;
        impl BaseTr for S2 {}
        impl Tr for S2 {}
        impl BaseTr for () {}
        impl Tr for () {
            const C: u32 = 3;
        }
        fn main() {
            println!("{}", S1::C);
            println!("{}", S2::C);
            println!("{}", <S1>::C);
            println!("{}", <S2>::C);
            println!("{}", <()>::C);
            println!("{}", <S1 as Tr>::C);
            println!("{}", <S2 as Tr>::C);
            println!("{}", <() as Tr>::C);
        }
        "#,
        "
        1
        0
        1
        0
        3
        1
        0
        3
        ",
    );
}

#[test]
fn trait_const_read_through_default_method() {
    // The const is named as `Self::N` from a default method, so which one it is only
    // becomes clear once `Self` is known.
    assert_output(
        r#"
        trait Tr {
            const N: u32 = 1;
            fn get(&self) -> u32 {
                Self::N
            }
        }
        struct A;
        struct B;
        impl Tr for A {}
        impl Tr for B {
            const N: u32 = 2;
        }
        fn main() {
            println!("{}", A.get());
            println!("{}", B.get());
        }
        "#,
        "
        1
        2
        ",
    );
}

#[test]
fn trait_default_param_chain() {
    assert_output(
        r#"
        trait Tr<A = Self, B = A> {
            fn a() {
                println!("{}", 1);
            }
        }

        impl Tr for u32 {}

        fn main() {
            <u32 as Tr>::a();
            <u32 as Tr<u32, u32>>::a();
        }
        "#,
        "
        1
        1
        ",
    );
}

#[test]
fn call_through_trait_path() {
    assert_output(
        r#"
        trait Greet {
            fn greet(&self) -> u32;
            fn twice(&self) -> u32 {
                Greet::greet(self) + Greet::greet(self)
            }
        }

        struct A;
        struct B;

        impl Greet for A {
            fn greet(&self) -> u32 {
                7
            }
        }

        impl Greet for B {
            fn greet(&self) -> u32 {
                10
            }
        }

        fn main() {
            println!("{}", Greet::greet(&A));
            println!("{}", Greet::greet(&B));
            println!("{}", Greet::twice(&A));
            println!("{}", core::clone::Clone::clone(&5u32));
        }
        "#,
        "
        7
        10
        14
        5
        ",
    );
}

#[test]
fn trait_blanket_impl() {
    assert_output(
        r#"
        trait Tr1 {
            fn f1(self) -> u32;
        }
        trait Tr2 {
            fn f2(self) -> u32;
        }
        impl<T: Tr1> Tr2 for T {
            fn f2(self) -> u32 {
                self.f1() * 2u32
            }
        }

        struct S(u32);
        impl Tr1 for S {
            fn f1(self) -> u32 {
                self.0
            }
        }

        fn main() {
            println!("{}", S(3).f1());
            println!("{}", S(3).f2());
        }
        "#,
        "
        3
        6
        ",
    );
}

#[test]
fn trait_blanket_impl_unsatisfied_bound() {
    assert_error!(
        r#"
        trait Tr1 {
            fn f1(self) -> u32;
        }
        trait Tr2 {
            fn f2(self) -> u32;
        }
        impl<T: Tr1> Tr2 for T {
            fn f2(self) -> u32 {
                self.f1() * 2u32
            }
        }

        struct S(u32);

        fn main() {
            println!("{}", S(3).f2());
        }
        "#,
        rustc: "the method `f2` exists for struct `S`, but its trait bounds were not satisfied",
        @r#"
    Error: the method `f2` exists for struct `crate::S`, but its trait bounds were not satisfied
        ╭─[ main.rs:16:25 ]
        │
     16 │     println!("{}", S(3).f2());
        │                         ─┬
        │                          ╰── method cannot be called due to unsatisfied trait bounds
        │
        ├─[ main.rs:16:25 ]
        │
      8 │     fn f2(self) -> u32 {
        │        ─┬
        │         ╰── method `f2` from trait `crate::Tr2` is unavailable:
        │         │
        │         ╰── the trait bound `crate::S: crate::Tr1` is not satisfied
        │
        ├─[ main.rs:16:25 ]
        │
      7 │ impl<T: Tr1> Tr2 for T {
        │         ─┬─
        │          ╰─── trait bound introduced here
      8 │     fn f2(self) -> u32 {
        │        ─┬
        │         ╰── trait `crate::Tr1` is not implemented for struct `crate::S`
        │         │
        │         ╰── the trait bound `&crate::S: crate::Tr1` is not satisfied
        │         │
        │         ╰── trait `crate::Tr1` is not implemented for type `&crate::S`
        │         │
        │         ╰── the trait bound `&mut crate::S: crate::Tr1` is not satisfied
        │         │
        │         ╰── trait `crate::Tr1` is not implemented for type `&mut crate::S`
    ────╯
    "#
    );
}

#[test]
fn self_type_in_trait_const() {
    assert_output(
        r#"
        trait Tr {
            const C: Self;
        }
        #[derive(Debug)]
        struct S;
        impl Tr for S {
            const C: Self = S;
        }
        fn main() {
            println!("{:?}", S::C);
        }
        "#,
        "S",
    );
}

#[test]
fn self_type_in_trait_const_default() {
    assert_output(
        r#"
        const fn f<T>() -> u32 {
            1
        }
        trait Tr: Sized {
            const C: u32 = f::<Self>();
        }
        struct S;
        impl Tr for S {}
        fn main() {
            println!("{}", S::C);
        }
        "#,
        "1",
    );
}

#[test]
fn associated_type() {
    assert_output(
        r#"
        trait Tr {
            type T;
        }
        struct S;
        impl Tr for S {
            type T = u32;
        }
        fn f(x: <S as Tr>::T) {
            println!("{}", x);
        }
        fn main() {
            f(1);
        }
        "#,
        "1",
    );
}

#[test]
fn associated_type_in_struct() {
    assert_output(
        r#"
        trait Tr {
            type AT;
        }
        #[derive(Debug)]
        struct S<T: Tr>(T::AT);
        fn f(s: S<u32>) {
            println!("{:?}", s);
        }
        impl Tr for u32 {
            type AT = u64;
        }

        fn main() {
            f(S(1u64));
        }
        "#,
        "S(1)",
    );
}

#[test]
fn path_primitive_associated_type() {
    assert_output(
        r#"
        fn main() {
            let x = u32::clone(&1);
            println!("{}", x);
        }
        "#,
        "
        1
        ",
    );
}

#[test]
fn path_primitive_reexport_associated_type() {
    assert_output(
        r#"
        use u32 as U;

        fn main() {
            let x = U::clone(&1);
            println!("{}", x);
        }
        "#,
        "
        1
        ",
    );
}

#[test]
fn blanket_impl_const() {
    assert_output(
        r#"
        trait Tr: Sized {
            const C: u32 = 1;
        }
        impl<T> Tr for T {}

        fn main() {
            println!("{}", <i32 as Tr>::C);
        }
        "#,
        "
        1
        ",
    );
}

#[test]
fn trait_with_two_associated_types() {
    assert_output(
        r#"
        trait Tr {
            type A;
            type B;
            fn f(&self) -> Self::B;
        }
        struct S;
        impl Tr for S {
            type A = u32;
            type B = u64;
            fn f(&self) -> u64 {
                7
            }
        }
        fn main() {
            println!("{}", S.f());
        }
        "#,
        "7",
    );
}

#[test]
fn trait_with_two_generic_functions() {
    assert_output(
        r#"
        trait Tr {
            fn a<T>(x: T) -> T;
            fn b<U>(x: U) -> U;
        }
        struct S;
        impl Tr for S {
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
fn associated_const_used_as_type() {
    assert_error!(
        r#"
        trait Tr {
            const N: u32;
        }
        struct S;
        impl Tr for S {
            const N: u32 = 1;
        }
        fn main() {
            let x: <S as Tr>::N = 1;
        }
        "#,
        rustc: "expected associated type, found associated constant `Tr::N`",
        @"
    Error: cannot find `N` in trait `crate::Tr`
       ╭─[ main.rs:9:23 ]
       │
     9 │     let x: <S as Tr>::N = 1;
       │                       ┬
       │                       ╰── not found
       │
       ├─[ main.rs:9:23 ]
       │
     6 │     const N: u32 = 1;
       │           ┬
       │           ╰── expected type namespace item, provided const `N`
    ───╯
    "
    );
}

#[test]
fn associated_type_used_as_value() {
    assert_error!(
        r#"
        trait Tr {
            type A;
        }
        struct S;
        impl Tr for S {
            type A = u32;
        }
        fn main() {
            let x = <S as Tr>::A;
        }
        "#,
        rustc: "expected method or associated constant, found associated type `Tr::A`",
        @"
    Error: cannot find `A` in trait `crate::Tr`
       ╭─[ main.rs:9:24 ]
       │
     9 │     let x = <S as Tr>::A;
       │                        ┬
       │                        ╰── not found
       │
       ├─[ main.rs:9:24 ]
       │
     6 │     type A = u32;
       │          ┬
       │          ╰── expected value namespace item, provided associated type `A`
    ───╯
    "
    );
}

// Trait impls are now keyed by `(TraitPath, Vec<ParameterValue>)`, so selecting between
// two impls of the same generic trait has to discriminate on the argument value.
#[test]
fn generic_trait_impl_selected_by_argument() {
    assert_output(
        r#"
        trait Convert<T> {
            fn convert(&self) -> u32;
        }

        struct S(u32);

        impl Convert<u32> for S {
            fn convert(&self) -> u32 {
                self.0
            }
        }

        impl Convert<bool> for S {
            fn convert(&self) -> u32 {
                self.0 + 100
            }
        }

        fn main() {
            let s = S(1);
            println!("{}", <S as Convert<u32>>::convert(&s));
            println!("{}", <S as Convert<bool>>::convert(&s));
        }
        "#,
        "
        1
        101
        ",
    );
}

/// Implementing a trait implies implementing its supertraits, so an associated type
/// declared on one of those is what `Self::` names inside the subtrait's impl -- even
/// though the impl that declares it is a different one, with parameters of its own.
#[test]
fn supertrait_associated_type_through_self() {
    assert_output(
        r#"
        trait Base {
            type Out;

            fn get(&self) -> Self::Out;
        }

        trait Derived: Base {
            fn twice(&self) -> Self::Out;
        }

        struct S<T>(T);

        impl<T: Copy> Base for S<T> {
            type Out = T;

            fn get(&self) -> T {
                self.0
            }
        }

        impl<T: Copy> Derived for S<T> {
            fn twice(&self) -> Self::Out {
                self.get()
            }
        }

        fn main() {
            let s = S(21u32);
            println!("{}", s.twice());
        }
        "#,
        "21",
    );
}

/// A self type that merely *contains* a parameter still picks its impl out by shape, so the
/// projection resolves and the tuple it names can be destructured. Only a self type that is
/// nothing but a parameter has to wait for an equality constraint.
#[test]
fn associated_type_projected_through_parameterized_self_type() {
    assert_output(
        r#"
        trait Pair {
            type Item;

            fn get(&self) -> Self::Item;
        }

        struct W<T>(T);

        impl<T: Clone> Pair for W<T> {
            type Item = (u32, T);

            fn get(&self) -> (u32, T) {
                (7, self.0.clone())
            }
        }

        fn first<T: Clone>(w: &W<T>) -> u32 {
            let p: <W<T> as Pair>::Item = w.get();
            let (i, _) = p;
            i
        }

        fn main() {
            println!("{}", first(&W(1u32)));
        }
        "#,
        "7",
    );
}

#[test]
fn associated_type_projected_through_generic_impl() {
    assert_output(
        r#"
        trait Holder<T> {
            type Out;

            fn get(&self) -> Self::Out;
        }

        struct S(u32);

        impl Holder<u32> for S {
            type Out = u32;

            fn get(&self) -> Self::Out {
                self.0
            }
        }

        fn main() {
            let s = S(5);
            println!("{}", <S as Holder<u32>>::get(&s));
        }
        "#,
        "5",
    );
}

#[test]
fn trait_default_method_with_own_type_param() {
    assert_output(
        r#"
        trait Tr {
            fn get<T>(&self, v: T) -> T {
                v
            }
        }

        struct S;

        impl Tr for S {}

        fn main() {
            let s = S;
            println!("{}", s.get(5u32));
        }
        "#,
        "5",
    );
}

#[test]
fn trait_default_method_with_own_type_param_overridden() {
    assert_output(
        r#"
        trait Tr {
            fn get<T>(&self, v: T) -> T {
                v
            }
        }

        struct S;

        impl Tr for S {
            fn get<T>(&self, v: T) -> T {
                v
            }
        }

        fn main() {
            let s = S;
            println!("{}", s.get(7u32));
        }
        "#,
        "7",
    );
}

#[test]
fn trait_default_method_own_type_param_from_turbofish() {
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

        trait Tr {
            fn get<T: Named>(&self) -> u32 {
                T::name()
            }
        }

        struct S;

        impl Tr for S {}

        fn main() {
            let s = S;
            println!("{}", s.get::<u32>());
        }
        "#,
        "7",
    );
}

#[test]
fn trait_default_method_own_type_param_unsatisfied_bound() {
    assert_error!(
        r#"
        trait Named {
            fn name() -> u32;
        }

        trait Tr {
            fn get<T: Named>(&self) -> u32 {
                T::name()
            }
        }

        struct S;

        impl Tr for S {}

        fn main() {
            let s = S;
            println!("{}", s.get::<u32>());
        }
        "#,
        rustc: "the trait bound `u32: Named` is not satisfied",
        @r#"
    Error: the trait bound `u32: crate::Named` is not satisfied
        ╭─[ main.rs:17:22 ]
        │
     17 │     println!("{}", s.get::<u32>());
        │                      ─┬─
        │                       ╰─── unsatisfied trait bound
        │
        ├─[ main.rs:17:22 ]
        │
      6 │     fn get<T: Named>(&self) -> u32 {
        │               ──┬──
        │                 ╰──── trait bound introduced here
        │
     17 │     println!("{}", s.get::<u32>());
        │                      ─┬─
        │                       ╰─── trait `crate::Named` is not implemented for primitive type `u32`
    ────╯
    "#
    );
}

/// What a trait alias says about an associated type is known wherever the alias is a
/// bound.
#[test]
fn trait_alias_bound_gives_associated_type() {
    assert_output(
        r#"
        #![feature(trait_alias)]

        trait Carrier {
            type Item;
            fn get(&self) -> Self::Item;
        }

        trait Counter = Carrier<Item = u32>;
        trait Tally = Counter;

        struct Cell;

        impl Carrier for Cell {
            type Item = u32;

            fn get(&self) -> u32 {
                7
            }
        }

        fn show<C: Counter>(value: &C) -> u32 {
            Carrier::get(value)
        }

        fn show_nested<C: Tally>(value: &C) -> u32 {
            let item: u32 = Carrier::get(value);
            item
        }

        fn main() {
            println!("{}", show(&Cell));
            println!("{}", show_nested(&Cell));
        }
        "#,
        "7\n7",
    );
}

#[test]
fn trait_alias_bound() {
    assert_output(
        r#"
        #![feature(trait_alias)]

        trait Carrier {
            type Item;
            fn get(&self) -> Self::Item;
        }

        trait Counter = Carrier<Item = u32>;

        struct Cell;

        impl Carrier for Cell {
            type Item = u32;

            fn get(&self) -> u32 {
                7
            }
        }

        fn show<C: Counter>(value: &C) -> u32 {
            value.get()
        }

        fn main() {
            println!("{}", show(&Cell));
        }
        "#,
        "7",
    );
}

/// `Pointee` is one of the traits `rustc` implements for every type rather than `core`
/// declaring the impls. The two the interpreter generates -- the thin one for everything
/// sized and the one that gives a slice its length -- coexist because `Sized` is decided
/// from the shape of the type, which keeps the blanket impl off `[T]`.
#[test]
fn pointer_metadata_is_known_for_every_type() {
    assert_output(
        r#"
        #![feature(ptr_metadata)]
        fn main() {
            let thin: <u32 as core::ptr::Pointee>::Metadata = ();
            let wide: <[u32] as core::ptr::Pointee>::Metadata = 3;
            println!("{:?}", thin);
            println!("{:?}", wide);
        }
        "#,
        "
        ()
        3
        ",
    );
}

/// `core::cmp::max` reaches `Ord::max` through its own `T: Ord` bound. The bound is what
/// proves the trait holds, so the call must bind to the trait's declaration: picking an
/// impl for a bare parameter can only ever pick a blanket one, and `impl<F: FnPtr> Ord for F`
/// would then be chosen for every `T`, dragging an unsatisfiable `T: FnPtr` along.
#[test]
fn trait_method_on_parameter_ignores_blanket_impls() {
    assert_output(
        r#"
        fn main() {
            println!("{}", core::cmp::max(2, 7));
            println!("{}", core::cmp::min(2, 7));
            let a: usize = 3;
            println!("{}", core::cmp::max(a, 1));
        }
        "#,
        "
        7
        2
        3
        ",
    );
}

/// The same through a qualified path: `<T as Tr>::f` with `T: Tr` in scope names the trait's
/// declaration, as `core::fmt::rt::Argument::new_debug` does with `<T as Debug>::fmt`. Taking
/// the blanket impl instead would fail as soon as `T` is instantiated with `X`. A `T` that
/// only the blanket impl covers still reaches it through that impl.
#[test]
fn qualified_trait_path_on_parameter_prefers_bound_over_blanket_impl() {
    assert_output(
        r#"
        trait Marker {}
        trait Tr {
            fn f(&self) -> u32;
        }
        impl<F: Marker> Tr for F {
            fn f(&self) -> u32 {
                1
            }
        }
        struct X;
        impl Tr for X {
            fn f(&self) -> u32 {
                2
            }
        }
        struct Y;
        impl Marker for Y {}

        fn by_bound<T: Tr>(x: &T) -> u32 {
            <T as Tr>::f(x)
        }
        fn by_pointer<T: Tr>(x: &T) -> u32 {
            let f: fn(&T) -> u32 = <T as Tr>::f;
            f(x)
        }
        fn by_blanket_impl<T: Marker>(x: &T) -> u32 {
            <T as Tr>::f(x)
        }
        fn main() {
            println!("{}", by_bound(&X));
            println!("{}", by_bound(&Y));
            println!("{}", by_pointer(&X));
            println!("{}", by_blanket_impl(&Y));
        }
        "#,
        "
        2
        1
        2
        1
        ",
    );
}

/// `S::from(x)` names no trait arguments, so every impl of `From` for `S` offers a `from` --
/// including `core`'s blanket `From<T> for T`. Which one runs is for the argument to decide,
/// so the name resolves to the trait's own declaration and inference picks the impl, exactly
/// as it does for `From::from(x)`.
#[test]
fn associated_function_from_one_of_several_trait_impls() {
    assert_output(
        r#"
        struct S(u32);

        impl From<u32> for S {
            fn from(v: u32) -> S {
                S(v)
            }
        }

        impl From<bool> for S {
            fn from(v: bool) -> S {
                S(if v { 1 } else { 0 })
            }
        }

        trait Make {
            fn make(x: u32) -> Self;
        }

        impl Make for S {
            fn make(x: u32) -> S {
                S(x + 100)
            }
        }

        fn main() {
            println!("{}", S::from(5u32).0);
            println!("{}", S::from(true).0);
            // An unsuffixed literal takes its type from the impl that can accept it.
            println!("{}", S::from(7).0);
            // `core`'s blanket `From<T> for T` is one of the candidates too.
            println!("{}", S::from(S(42)).0);
            println!("{}", u32::from(5u8));
            println!("{}", i64::from(-3i32));
            // A trait with one impl resolves as well.
            println!("{}", S::make(1).0);
            let s: S = 9u32.into();
            println!("{}", s.0);
            println!("{}", <S as From<bool>>::from(false).0);
        }
        "#,
        "
        5
        1
        7
        42
        5
        -3
        101
        9
        0
        ",
    );
}

/// The argument of the trait can be inferred through the impl: `W<u8>` fixes the impl's `T`,
/// and that is what tells `fresh()` what to produce.
#[test]
fn trait_impl_infers_the_argument_type() {
    assert_output(
        r#"
        struct W<T>(T);
        struct N<T>(T);

        impl<T> From<N<T>> for W<T> {
            fn from(n: N<T>) -> W<T> {
                W(n.0)
            }
        }

        fn fresh<T: Default>() -> N<T> {
            N(T::default())
        }

        fn main() {
            let w: W<u8> = W::from(fresh());
            println!("{}", w.0);
            let v: W<bool> = W::from(fresh());
            println!("{}", v.0);
        }
        "#,
        "
        0
        false
        ",
    );
}

/// No impl accepts the argument, so the bound that would have to hold is what is reported.
#[test]
fn associated_function_with_no_matching_trait_impl() {
    assert_error!(
        r#"
        struct S(u32);

        impl From<u32> for S {
            fn from(v: u32) -> S {
                S(v)
            }
        }

        fn main() {
            println!("{}", S::from(true).0);
        }
        "#,
        rustc: "the trait bound `S: From<bool>` is not satisfied",
        @r#"
    Error: the trait bound `crate::S: core::convert::From<bool>` is not satisfied
        ╭─[ main.rs:10:20 ]
        │
     10 │     println!("{}", S::from(true).0);
        │                    ───┬───
        │                       ╰───── trait bound not satisfied
        │
        ├─[ main.rs:10:20 ]
        │
      3 │ impl From<u32> for S {
        │ ──┬─
        │   ╰─── `crate::S` implements `core::convert::From<u32>`
    ────╯
    "#
    );
}

/// Two traits in scope both offering the name is a real ambiguity, and stays one.
#[test]
fn associated_function_from_two_traits_is_ambiguous() {
    assert_error!(
        r#"
        struct S(u32);

        trait A {
            fn pick(x: u32) -> Self;
        }

        trait B {
            fn pick(x: u32) -> Self;
        }

        impl A for S {
            fn pick(x: u32) -> S {
                S(x)
            }
        }

        impl B for S {
            fn pick(x: u32) -> S {
                S(x + 1)
            }
        }

        fn main() {
            println!("{}", S::pick(1).0);
        }
        "#,
        rustc: "multiple applicable items in scope",
        @r#"
    Error: cannot find `pick` in `crate::S`
        ╭─[ main.rs:24:23 ]
        │
     24 │     println!("{}", S::pick(1).0);
        │                       ──┬─
        │                         ╰─── not found
        │                         │
        │                         ╰─── multiple items with the same name are available
        │
        ├─[ main.rs:24:23 ]
        │
     12 │     fn pick(x: u32) -> S {
        │        ──┬─
        │          ╰─── possible item here
        │
     18 │     fn pick(x: u32) -> S {
        │        ──┬─
        │          ╰─── possible item here
    ────╯
    "#
    );
}

#[test]
fn trait_default_method_on_generic_impl() {
    assert_output(
        r#"
        struct S<T>(T);

        trait Tr {
            fn get(&self) -> u32;
            fn get_twice(&self) -> u32 {
                self.get() * 2
            }
        }

        impl<T> Tr for S<T> {
            fn get(&self) -> u32 {
                5
            }
        }

        fn main() {
            println!("{}", S(1).get_twice());
        }
        "#,
        "10",
    );
}

#[test]
fn trait_default_method_on_generic_impl_through_type_param() {
    assert_output(
        r#"
        struct S<T>(T);

        trait Tr {
            fn get(&self) -> u32;
            fn get_twice(&self) -> u32 {
                self.get() * 2
            }
        }

        impl<T> Tr for S<T> {
            fn get(&self) -> u32 {
                5
            }
        }

        fn call<T>(s: &S<T>) -> u32 {
            s.get_twice()
        }

        fn main() {
            println!("{}", call(&S(1)));
        }
        "#,
        "10",
    );
}

#[test]
fn trait_default_method_on_generic_impl_overridden() {
    assert_output(
        r#"
        struct S<T>(T);

        trait Tr {
            fn get(&self) -> u32;
            fn get_twice(&self) -> u32 {
                self.get() * 2
            }
        }

        impl<T> Tr for S<T> {
            fn get(&self) -> u32 {
                5
            }
            fn get_twice(&self) -> u32 {
                99
            }
        }

        fn main() {
            println!("{}", S(1).get_twice());
        }
        "#,
        "99",
    );
}

#[test]
fn trait_default_method_on_const_generic_impl() {
    assert_output(
        r#"
        struct Arr<const N: usize>;

        trait Tr {
            fn get(&self) -> usize;
            fn twice(&self) -> usize {
                self.get() * 2
            }
        }

        impl<const N: usize> Tr for Arr<N> {
            fn get(&self) -> usize {
                N
            }
        }

        fn main() {
            println!("{}", Arr::<3>.twice());
        }
        "#,
        "6",
    );
}

#[test]
fn trait_default_methods_with_mutual_bounds_on_generic_impls() {
    assert_output(
        r#"
        struct S<T>(T);

        trait A {
            fn a(&self) -> u32;
            fn via_b(&self) -> u32
            where
                Self: B,
            {
                self.b()
            }
        }

        trait B {
            fn b(&self) -> u32;
            fn via_a(&self) -> u32
            where
                Self: A,
            {
                self.a()
            }
        }

        impl<T> A for S<T> {
            fn a(&self) -> u32 {
                1
            }
        }

        impl<T> B for S<T> {
            fn b(&self) -> u32 {
                2
            }
        }

        fn main() {
            let s = S(0);
            println!("{}", s.via_b());
            println!("{}", s.via_a());
        }
        "#,
        "
        2
        1
        ",
    );
}

/// The trait's `T` appears nowhere in the method's signature, so only the impl that matches
/// `Self` and `I` can tell what it is -- the pattern of `Vec::extend_from_slice`, which calls
/// `SpecExtend<T, I>::spec_extend` with a `slice::Iter` from inside a generic impl. The
/// `Iterator<Item = T>` impl has to be ruled out for that, even though `T` is a parameter.
#[test]
fn trait_param_inferred_from_impl() {
    assert_output(
        r#"
        #![feature(specialization)]
        #![allow(incomplete_features)]
        struct V<T>(T);
        struct It<'a, T>(&'a T);

        impl<'a, T> Iterator for It<'a, T> {
            type Item = &'a T;
            fn next(&mut self) -> Option<&'a T> {
                None
            }
        }

        trait Spec<T, I> {
            fn spec(&mut self, iter: I) -> u32;
        }

        impl<'a, T: 'a, I: Iterator<Item = &'a T>> Spec<&'a T, I> for V<T> {
            fn spec(&mut self, _iter: I) -> u32 {
                7
            }
        }

        impl<T, I: Iterator<Item = T>> Spec<T, I> for V<T> {
            default fn spec(&mut self, _iter: I) -> u32 {
                1
            }
        }

        impl<T> V<T> {
            fn extend_from(&mut self, other: &T) -> u32 {
                self.spec(It(other))
            }
        }

        fn main() {
            let mut v = V(1_u32);
            let x = 1_u32;
            println!("{}", v.extend_from(&x));
        }
        "#,
        "
        7
        ",
    );
}

/// Overlapping impls are specialization: the `T: Copy` impl is the more specific one, since
/// `Copy: Clone`, and it overrides a `default fn`.
///
/// Both impls instantiate to `V<u32>: Spec<It<u32>>`, so this also checks that the second one
/// is not handed the first one's cached instantiation.
#[test]
fn overlapping_impls_choose_most_specific() {
    assert_output(
        r#"
        #![feature(specialization)]
        #![allow(incomplete_features)]
        struct V<T>(T);
        struct It<T>(T);

        trait Spec<I> {
            fn spec(&self, iter: I) -> u32;
        }

        impl<T: Clone, I> Spec<I> for V<T> {
            default fn spec(&self, _iter: I) -> u32 {
                1
            }
        }

        impl<T: Copy> Spec<It<T>> for V<T> {
            fn spec(&self, _iter: It<T>) -> u32 {
                2
            }
        }

        impl<T: Clone> V<T> {
            fn call(&self) -> u32 {
                self.spec(It(self.0.clone()))
            }
        }

        fn main() {
            println!("{}", V(1_u32).call());
        }
        "#,
        "
        2
        ",
    );
}

/// `T` is named only by the equality constraint on `I`, so it is inferred from
/// `<slice::Iter<u32> as Iterator>::Item`.
#[test]
fn fn_param_inferred_from_associated_type_bound() {
    assert_output(
        r#"
        fn first<T, I: Iterator<Item = T>>(mut iter: I) -> T {
            iter.next().unwrap()
        }

        fn main() {
            let a = [1_u32, 2, 3];
            println!("{}", first(a.iter()));
        }
        "#,
        "
        1
        ",
    );
}

/// The parameters only an equality constraint names, in three places: `count`'s `T` at the
/// call, `Iterator::cloned`'s `T` from `Self: Iterator<Item = &'a T>` in a generic body, and
/// the `T` of `impl Iterator for Cloned<I>`, which is what `Cloned<I>::Item` is.
#[test]
fn impl_param_inferred_from_associated_type_bound() {
    assert_output(
        r#"
        fn count<'a, T: Clone + 'a, I: Iterator<Item = &'a T>>(iter: I) -> u32 {
            let mut n = 0;
            for _ in iter.cloned() {
                n += 1;
            }
            n
        }

        fn main() {
            let a = [1_u32, 2, 3];
            println!("{}", count(a.iter()));
        }
        "#,
        "
        3
        ",
    );
}

/// In a blanket impl, `I::Item` names the item of `I`'s declared bound, not of the trait
/// being implemented -- which `I` implements too, by this very impl -- in the impl's
/// associated type, a method signature and a body alike. `Self::Item` and `Self::first` name
/// the implemented trait's items.
#[test]
fn blanket_impl_associated_type_from_bound() {
    assert_output(
        r#"
        trait Named {
            type Item;
            fn first(self) -> Option<Self::Item>;
            fn first_or(self, default: Self::Item) -> Self::Item;
        }
        impl<I: Iterator> Named for I {
            type Item = I::Item;
            fn first(mut self) -> Option<I::Item> {
                let item: Option<I::Item> = self.next();
                item
            }
            fn first_or(self, default: Self::Item) -> Self::Item {
                match Self::first(self) {
                    Some(item) => item,
                    None => default,
                }
            }
        }
        fn main() {
            println!("{}", (7u32..9).first().unwrap());
            println!("{}", (7u32..7).first_or(3));
        }
        "#,
        "
        7
        3
        ",
    );
}

/// An associated type in an `impl` sees the impl's `Self`, as its functions do.
#[test]
fn self_in_impl_associated_type() {
    assert_output(
        r#"
        struct S(u32);
        trait Make {
            type Output;
            fn make(x: u32) -> Self::Output;
        }
        impl Make for S {
            type Output = Self;
            fn make(x: u32) -> S {
                S(x)
            }
        }
        fn main() {
            let s: <S as Make>::Output = S::make(4);
            println!("{}", s.0);
        }
        "#,
        "
        4
        ",
    );
}

/// Associated items can be found through a bound declared on an associated type in the trait declaration.
/// Tested in a supertrait's default method, in a generic function, through a qualified path
/// and in an inherent impl.  `get` is reached through `Wide`'s supertrait.
#[test]
fn item_lookup_through_associated_type_bounds() {
    assert_output(
        r#"
        trait Bits: Copy {
            fn zero() -> Self;
            fn get(self) -> u32;
        }
        impl Bits for u32 {
            fn zero() -> Self {
                0
            }
            fn get(self) -> u32 {
                self + 7
            }
        }
        trait Wide: Bits {}
        impl Wide for u32 {}

        trait Float {
            type Int: Wide;
            fn bits(self) -> Self::Int;
        }
        impl Float for f32 {
            type Int = u32;
            fn bits(self) -> u32 {
                1
            }
        }

        trait FloatExt: Float {
            fn zero_bits() -> u32 {
                Self::Int::zero().get()
            }
            fn own_bits(self) -> u32
            where
                Self: Sized,
            {
                self.bits().get()
            }
        }
        impl FloatExt for f32 {}

        fn generic<F: Float>(f: F) -> u32 {
            F::Int::zero().get() + f.bits().get()
        }
        fn qualified<F: Float>() -> u32 {
            <F::Int as Bits>::zero().get()
        }

        struct W<F>(F);
        impl<F: Float> W<F> {
            fn bits(self) -> u32 {
                self.0.bits().get()
            }
        }

        fn main() {
            println!("{}", f32::zero_bits());
            println!("{}", 2.0f32.own_bits());
            println!("{}", generic(2.0f32));
            println!("{}", qualified::<f32>());
            println!("{}", W(2.0f32).bits());
        }
        "#,
        "
        7
        8
        15
        7
        8
        ",
    );
}

/// Inside a trait impl, a call of the trait's method is not tied to the impl's own trait
/// arguments: `self.spec(W(iter))` is a call of `Spec<W<I>>`, which the other impl provides.
#[test]
fn trait_impl_calls_method_of_other_instance() {
    assert_output(
        r#"
        struct V(u32);
        struct W<I>(I);

        trait Plain {}
        impl Plain for u8 {}

        trait Spec<I> {
            fn spec(&self, iter: I) -> u32;
        }

        impl<I: Plain> Spec<I> for V {
            fn spec(&self, iter: I) -> u32 {
                self.spec(W(iter))
            }
        }

        impl<I> Spec<W<I>> for V {
            fn spec(&self, _iter: W<I>) -> u32 {
                5
            }
        }

        fn main() {
            println!("{}", V(1).spec(1_u8));
        }
        "#,
        "
        5
        ",
    );
}

/// Overlapping impls where neither declares the method `default` are a conflict, not
/// specialization.
#[test]
fn overlapping_impls_without_default_conflict() {
    assert_error!(
        r#"
        struct V<T>(T);

        trait Spec {
            fn spec(&self) -> u32;
        }

        impl<T: Clone> Spec for V<T> {
            fn spec(&self) -> u32 {
                1
            }
        }

        impl<T: Copy> Spec for V<T> {
            fn spec(&self) -> u32 {
                2
            }
        }

        fn call<T: Clone>(v: &V<T>) -> u32 {
            v.spec()
        }

        fn main() {
            println!("{}", call(&V(1_u32)));
        }
        "#,
        rustc: "conflicting implementations of trait `Spec` for type `V<_>`",
        @"
    Error: conflicting implementations of trait `crate::Spec` for type `crate::V<u32>`
        ╭─[ main.rs:7:1 ]
        │
      7 │ impl<T: Clone> Spec for V<T> {
        │ ──┬─
        │   ╰─── matching implementation here
        │
     13 │ impl<T: Copy> Spec for V<T> {
        │ ──┬─
        │   ╰─── this implementation is the most specific, but `spec` is not `default` in every one it overrides
    ────╯
    "
    );
}

/// Neither impl is more specific than the other, so `default` does not help.
#[test]
fn overlapping_impls_without_most_specific_conflict() {
    assert_error!(
        r#"
        #![feature(specialization)]
        #![allow(incomplete_features)]
        struct V<T>(T);

        trait Spec {
            fn spec(&self) -> u32;
        }

        impl<T: Clone> Spec for V<T> {
            default fn spec(&self) -> u32 {
                1
            }
        }

        impl<T: PartialEq> Spec for V<T> {
            default fn spec(&self) -> u32 {
                2
            }
        }

        fn call<T: Clone>(v: &V<T>) -> u32 {
            v.spec()
        }

        fn main() {
            println!("{}", call(&V(1_u32)));
        }
        "#,
        rustc: "conflicting implementations of trait `Spec` for type `V<_>`",
        @"
    Error: conflicting implementations of trait `crate::Spec` for type `crate::V<u32>`
        ╭─[ main.rs:9:1 ]
        │
      9 │ impl<T: Clone> Spec for V<T> {
        │ ──┬─
        │   ╰─── matching implementation here
        │
     15 │ impl<T: PartialEq> Spec for V<T> {
        │ ──┬─
        │   ╰─── matching implementation here
    ────╯
    "
    );
}

/// `impl<T: Show>` is implicitly `T: Sized`, which makes it more specific than
/// `impl<T: Show + ?Sized>` -- the pattern of `Write::write_fmt`'s `SpecWriteFmt`.
#[test]
fn sized_impl_specializes_unsized_one() {
    assert_output(
        r#"
        #![feature(specialization)]
        #![allow(incomplete_features)]
        trait Show {}
        impl Show for u32 {}

        trait Spec {
            fn spec(self) -> u32;
        }

        impl<T: Show + ?Sized> Spec for &T {
            default fn spec(self) -> u32 {
                1
            }
        }

        impl<T: Show> Spec for &T {
            fn spec(self) -> u32 {
                2
            }
        }

        fn main() {
            println!("{}", (&1_u32).spec());
        }
        "#,
        "
        2
        ",
    );
}

/// A trait const without a default is the impl's, once `Self` is known: through a bound on a
/// parameter, on an associated type in a supertrait's default method, and through a
/// qualified path on an associated type.
#[test]
fn trait_const_without_default_through_bounds() {
    assert_output(
        r#"
        trait Int: Copy {
            const ZERO: Self;
            fn get(self) -> u32;
        }
        impl Int for u32 {
            const ZERO: Self = 7;
            fn get(self) -> u32 {
                self
            }
        }
        trait Float {
            type Int: Int;
        }
        impl Float for f32 {
            type Int = u32;
        }
        trait FloatExt: Float {
            fn zero_bits() -> u32 {
                Self::Int::ZERO.get()
            }
        }
        impl FloatExt for f32 {}
        fn param<T: Int>() -> u32 {
            T::ZERO.get()
        }
        fn qualified<F: Float>() -> u32 {
            <F::Int as Int>::ZERO.get()
        }
        fn main() {
            println!("{}", param::<u32>());
            println!("{}", f32::zero_bits());
            println!("{}", qualified::<f32>());
        }
        "#,
        "
        7
        7
        7
        ",
    );
}

/// `Self::Output` in `impl Or<W<T>> for T` is this impl's, even though a bound states the
/// `Output` of `T: Or<T>`: that is another instance of the trait.
///
/// The trait is a local stand-in for `BitOr`, which the orphan rules do not let anyone
/// implement for a bare `T`.
#[test]
fn impl_projection_is_not_another_instances_bound() {
    assert_output(
        r#"
        trait Or<Rhs = Self> {
            type Output;
            fn or(self, rhs: Rhs) -> Self::Output;
        }
        impl Or for u32 {
            type Output = u32;
            fn or(self, rhs: u32) -> u32 {
                self | rhs
            }
        }
        #[derive(Clone, Copy)]
        struct W<T>(T);
        impl<T: Copy> W<T> {
            fn new(x: T) -> Self {
                W(x)
            }
            fn get(self) -> T {
                self.0
            }
        }
        impl<T: Copy + Or<Output = T>> Or<W<T>> for T {
            type Output = W<T>;
            fn or(self, rhs: W<T>) -> Self::Output {
                W::new(Or::<T>::or(self, rhs.get()))
            }
        }
        fn main() {
            println!("{}", Or::<W<u32>>::or(1u32, W(2u32)).get());
        }
        "#,
        "
        3
        ",
    );
}

/// Two traits in scope that both have the method for the type are an ambiguity, and the
/// error lists them.
#[test]
fn method_from_two_traits_is_ambiguous() {
    assert_error!(
        r#"
        trait A {
            fn go(&self) -> u8 {
                1
            }
        }
        trait B {
            fn go(&self) -> u8 {
                2
            }
        }
        struct S;
        impl A for S {}
        impl B for S {}

        fn main() {
            let _x = S.go();
        }
        "#,
        rustc: "multiple applicable items in scope",
        @"
    Error: multiple items with the same name are available
        ╭─[ main.rs:16:16 ]
        │
     16 │     let _x = S.go();
        │                ─┬
        │                 ╰── ambiguous name
        │
        ├─[ main.rs:16:16 ]
        │
      2 │     fn go(&self) -> u8 {
        │        ─┬
        │         ╰── possible item here
        │
      7 │     fn go(&self) -> u8 {
        │        ─┬
        │         ╰── possible item here
    ────╯
    "
    );
}

/// A type that does not implement a trait does not implement its supertraits either,
/// and only the trait that is asked for is reported.
#[test]
fn unsatisfied_bound_is_reported_without_its_supertraits() {
    assert_error!(
        r#"
        struct S;

        fn need<T: Copy>(_value: T) {}

        fn main() {
            need(S);
        }
        "#,
        rustc: "the trait bound `S: Copy` is not satisfied",
        @"
    Error: the trait bound `crate::S: core::marker::Copy` is not satisfied
       ╭─[ main.rs:6:5 ]
       │
     6 │     need(S);
       │     ──┬─
       │       ╰─── trait bound not satisfied
       │
       ├─[ main.rs:6:5 ]
       │
     3 │ fn need<T: Copy>(_value: T) {}
       │            ──┬─
       │              ╰─── required by this bound in function `need`
    ───╯
    "
    );
}

/// When more than one `impl` can be the one a call goes to, the error says which
/// requirement is open and lists the `impl`s.
#[test]
fn ambiguous_trait_impl_lists_candidates() {
    assert_error!(
        r#"
        trait Tr<T> {
            fn get(&self) -> T;
        }
        struct S;
        impl Tr<u8> for S {
            fn get(&self) -> u8 {
                1
            }
        }
        impl Tr<u16> for S {
            fn get(&self) -> u16 {
                2
            }
        }

        fn main() {
            let _x = S.get();
        }
        "#,
        rustc: "type annotations needed",
        @"
    Error: type annotations needed: cannot infer the type of `_x`
        ╭─[ main.rs:17:9 ]
        │
     17 │     let _x = S.get();
        │         ─┬   ───┬───
        │          ╰──────────── consider giving `_x` an explicit type
        │                 │
        │                 ╰───── more than one `impl` can satisfy `crate::S: crate::Tr<_>`
        │
        ├─[ main.rs:17:9 ]
        │
      5 │ impl Tr<u8> for S {
        │ ──┬─
        │   ╰─── this `impl` applies
        │
     10 │ impl Tr<u16> for S {
        │ ──┬─
        │   ╰─── this `impl` applies
    ────╯
    "
    );
}

/// A method that takes `self` cannot be called through a reference to a value that is
/// not `Copy`.
#[test]
fn by_value_method_through_reference() {
    assert_error!(
        r#"
        struct S;
        impl S {
            fn consume(self) -> u8 {
                1
            }
        }

        fn main() {
            let s = &S;
            let _x = s.consume();
        }
        "#,
        rustc: "cannot move out of `*s` which is behind a shared reference",
        @"
    Error: cannot move out of a value of type `crate::S` to call method `consume`
        ╭─[ main.rs:10:16 ]
        │
     10 │     let _x = s.consume();
        │                ───┬───
        │                   ╰───── the method takes `self`, and the value is behind a dereference
    ────╯
    "
    );
}

#[test]
fn impl_method_leaves_out_a_lifetime_the_trait_method_names() {
    assert_output(
        r#"
        trait Show {
            fn show<'a, T: Copy>(&self, x: &'a T) -> T;
        }

        struct S;

        impl Show for S {
            fn show<T: Copy>(&self, x: &T) -> T {
                *x
            }
        }

        fn show_twice<P: Show>(p: &P) -> u32 {
            p.show(&1) + p.show::<u32>(&2)
        }

        fn main() {
            println!("{}", show_twice(&S));
        }
        "#,
        "3",
    );
}

#[test]
fn impl_items_can_differ_from_the_trait_where_rust_allows_it() {
    assert_output(
        r#"
        trait Shape {
            type Unit: Copy;
            const SIDES: u32;
            fn area<'a>(&'a self, scale: &'a Self::Unit) -> Self::Unit;
            fn describe<T: Copy + Default>(&self, extra: T) -> T;
            fn total(items: impl Iterator<Item = u32>) -> u32;
            unsafe fn raw(&self) -> u32;
            fn name(&self) -> &str {
                "shape"
            }
        }

        struct Square(u32);

        impl Shape for Square {
            type Unit = u32;
            const SIDES: u32 = 4;
            fn area(&self, factor: &u32) -> u32 {
                self.0 * self.0 * *factor
            }
            fn describe<U: Copy>(&self, other: U) -> U {
                other
            }
            fn total(items: impl Iterator<Item = u32>) -> u32 {
                let mut total = 0;
                for item in items {
                    total += item;
                }
                total
            }
            unsafe fn raw(&self) -> u32 {
                self.0
            }
        }

        struct Wrapper<T>(T);

        impl<T: Shape> Shape for Wrapper<T> {
            type Unit = T::Unit;
            const SIDES: u32 = T::SIDES;
            fn area<'b>(&'b self, scale: &'b T::Unit) -> T::Unit {
                self.0.area(scale)
            }
            fn describe<U: Copy + Default>(&self, extra: U) -> U {
                self.0.describe(extra)
            }
            fn total(items: impl Iterator<Item = u32>) -> u32 {
                T::total(items) + 1
            }
            unsafe fn raw(&self) -> u32 {
                unsafe { self.0.raw() }
            }
            fn name(&self) -> &str {
                "wrapper"
            }
        }

        fn raw_of<S: Shape>(shape: &S) -> u32 {
            unsafe { shape.raw() }
        }

        fn main() {
            let square = Square(3);
            println!("{} {}", square.area(&2), Square::SIDES);
            println!("{} {}", square.describe(7u8), square.name());
            println!("{} {}", Square::total(1..3), raw_of(&square));
            let wrapper = Wrapper(Square(2));
            println!("{} {}", wrapper.area(&5), Wrapper::<Square>::SIDES);
            println!("{} {}", wrapper.describe(8u8), wrapper.name());
            let total = Wrapper::<Square>::total(1..3);
            println!("{} {}", total, raw_of(&wrapper));
        }
        "#,
        "
        18 4
        7 shape
        3 3
        20 4
        8 wrapper
        4 2
        ",
    );
}

#[test]
fn impl_item_that_the_trait_does_not_declare() {
    assert_error!(
        r#"
        trait Shape {
            fn area(&self) -> u32;
        }

        struct Square(u32);

        impl Shape for Square {
            fn area(&self) -> u32 {
                self.0 * self.0
            }
            fn perimeter(&self) -> u32 {
                self.0 * 4
            }
        }

        fn main() {
            println!("{}", Square(2).area());
        }
        "#,
        rustc: "method `perimeter` is not a member of trait `Shape`",
        @r#"
    Error: no method `area` found for struct `crate::Square` in the current scope
        ╭─[ main.rs:17:30 ]
        │
     17 │     println!("{}", Square(2).area());
        │                              ──┬─
        │                                ╰─── unresolved name
        │
        ├─[ main.rs:17:30 ]
        │
      7 │ impl Shape for Square {
        │ ──┬─
        │   ╰─── note: this impl failed to parse
        │
     11 │     fn perimeter(&self) -> u32 {
        │        ────┬────
        │            ╰────── method `perimeter` is not a member of trait `Shape`
    ────╯
    "#
    );
}

#[test]
fn impl_item_of_another_kind_than_the_trait_declares() {
    assert_error!(
        r#"
        trait Shape {
            const SIDES: u32;
        }

        struct Square;

        impl Shape for Square {
            fn SIDES() -> u32 {
                4
            }
        }

        fn main() {
            println!("{}", Square::SIDES());
        }
        "#,
        rustc: "item `SIDES` is an associated method, which doesn't match its trait `Shape`",
        @r#"
    Error: cannot find `SIDES` in `crate::Square`
        ╭─[ main.rs:14:28 ]
        │
     14 │     println!("{}", Square::SIDES());
        │                            ──┬──
        │                              ╰──── not found
        │
        ├─[ main.rs:14:28 ]
        │
      7 │ impl Shape for Square {
        │ ──┬─
        │   ╰─── note: this impl failed to parse
      8 │     fn SIDES() -> u32 {
        │        ──┬──
        │          ╰──── item `SIDES` is an associated method, which doesn't match its trait `Shape`
        │
        ├─[ main.rs:14:28 ]
        │
      2 │     const SIDES: u32;
        │           ──┬──
        │             ╰──── item in trait
    ────╯
    "#
    );
}

#[test]
fn impl_without_an_item_the_trait_requires() {
    assert_error!(
        r#"
        trait Shape {
            type Unit;
            const SIDES: u32;
            fn area(&self) -> u32;
            fn name(&self) -> u32 {
                0
            }
        }

        struct Square(u32);

        impl Shape for Square {
            fn area(&self) -> u32 {
                self.0 * self.0
            }
        }

        fn main() {
            println!("{}", Square(2).area());
        }
        "#,
        rustc: "not all trait items implemented, missing: `Unit`, `SIDES`",
        @r#"
    Error: no method `area` found for struct `crate::Square` in the current scope
        ╭─[ main.rs:19:30 ]
        │
     19 │     println!("{}", Square(2).area());
        │                              ──┬─
        │                                ╰─── unresolved name
        │
        ├─[ main.rs:19:30 ]
        │
     12 │ impl Shape for Square {
        │ ──┬─
        │   ╰─── note: this impl failed to parse
        │   │
        │   ╰─── not all trait items implemented, missing: `Unit`, `SIDES`
        │
        ├─[ main.rs:19:30 ]
        │
      2 │     type Unit;
        │          ──┬─
        │            ╰─── `Unit` from trait
      3 │     const SIDES: u32;
        │           ──┬──
        │             ╰──── `SIDES` from trait
    ────╯
    "#
    );
}

#[test]
fn impl_method_without_the_receiver_the_trait_declares() {
    assert_error!(
        r#"
        trait Shape {
            fn area(&self) -> u32;
        }

        struct Square;

        impl Shape for Square {
            fn area() -> u32 {
                4
            }
        }

        fn main() {
            println!("{}", Square::area());
        }
        "#,
        rustc: "method `area` has a `&self` declaration in the trait, but not in the impl",
        @r#"
    Error: cannot find `area` in `crate::Square`
        ╭─[ main.rs:14:28 ]
        │
     14 │     println!("{}", Square::area());
        │                            ──┬─
        │                              ╰─── not found
        │
        ├─[ main.rs:14:28 ]
        │
      8 │     fn area() -> u32 {
        │        ──┬─
        │          ╰─── associated function `area` from trait `crate::Shape` is unavailable:
        │          │
        │          ╰─── method `area` has a `&self` declaration in the trait, but not in the impl
        │
        ├─[ main.rs:14:28 ]
        │
      2 │     fn area(&self) -> u32;
        │             ──┬──
        │               ╰──── `&self` used in trait
    ────╯
    "#
    );
}

#[test]
fn impl_method_with_a_receiver_the_trait_does_not_declare() {
    assert_error!(
        r#"
        trait Shape {
            fn area() -> u32;
        }

        struct Square(u32);

        impl Shape for Square {
            fn area(&self) -> u32 {
                self.0
            }
        }

        fn main() {
            println!("{}", Square(2).area());
        }
        "#,
        rustc: "method `area` has a `&self` declaration in the impl, but not in the trait",
        @r#"
    Error: no method `area` found for struct `crate::Square` in the current scope
        ╭─[ main.rs:14:30 ]
        │
     14 │     println!("{}", Square(2).area());
        │                              ──┬─
        │                                ╰─── unresolved name
        │
        ├─[ main.rs:14:30 ]
        │
      8 │     fn area(&self) -> u32 {
        │        ──┬─ ──┬──
        │          ╰───────── method `area` from trait `crate::Shape` is unavailable:
        │               │
        │               ╰──── method `area` has a `&self` declaration in the impl, but not in the trait
        │
        ├─[ main.rs:14:30 ]
        │
      2 │     fn area() -> u32;
        │        ──┬─
        │          ╰─── trait method declared without `&self`
    ────╯
    "#
    );
}

#[test]
fn impl_method_with_another_number_of_type_parameters() {
    assert_error!(
        r#"
        trait Shape {
            fn scaled<T>(&self) -> u32;
        }

        struct Square(u32);

        impl Shape for Square {
            fn scaled(&self) -> u32 {
                self.0
            }
        }

        fn main() {
            println!("{}", Square(2).scaled());
        }
        "#,
        rustc: "method `scaled` has 0 type parameters but its trait declaration has 1 type parameter",
        @r#"
    Error: no method `scaled` found for struct `crate::Square` in the current scope
        ╭─[ main.rs:14:30 ]
        │
     14 │     println!("{}", Square(2).scaled());
        │                              ───┬──
        │                                 ╰──── unresolved name
        │
        ├─[ main.rs:14:30 ]
        │
      8 │     fn scaled(&self) -> u32 {
        │        ───┬──
        │           ╰──── method `scaled` from trait `crate::Shape` is unavailable:
        │           │
        │           ╰──── method `scaled` has 0 type parameters but its trait declaration has 1 type parameter
        │
        ├─[ main.rs:14:30 ]
        │
      2 │     fn scaled<T>(&self) -> u32;
        │               ┬
        │               ╰── expected 1 type parameter
    ────╯
    "#
    );
}

#[test]
fn impl_method_with_a_type_parameter_for_an_impl_trait_argument() {
    assert_error!(
        r#"
        trait Shape {
            fn scaled(&self, by: impl Copy) -> u32;
        }

        struct Square(u32);

        impl Shape for Square {
            fn scaled<T: Copy>(&self, by: T) -> u32 {
                self.0
            }
        }

        fn main() {
            println!("{}", Square(2).scaled(1));
        }
        "#,
        rustc: "method `scaled` has incompatible signature for trait",
        @r#"
    Error: no method `scaled` found for struct `crate::Square` in the current scope
        ╭─[ main.rs:14:30 ]
        │
     14 │     println!("{}", Square(2).scaled(1));
        │                              ───┬──
        │                                 ╰──── unresolved name
        │
        ├─[ main.rs:14:30 ]
        │
      8 │     fn scaled<T: Copy>(&self, by: T) -> u32 {
        │        ───┬── ┬
        │           ╰────── method `scaled` from trait `crate::Shape` is unavailable:
        │               │
        │               ╰── method `scaled` has incompatible signature for trait
        │
        ├─[ main.rs:14:30 ]
        │
      2 │     fn scaled(&self, by: impl Copy) -> u32;
        │                          ──┬─
        │                            ╰─── declaration in trait here
    ────╯
    "#
    );
}

#[test]
fn impl_method_with_another_number_of_arguments() {
    assert_error!(
        r#"
        trait Shape {
            fn scaled(&self, by: u32) -> u32;
        }

        struct Square(u32);

        impl Shape for Square {
            fn scaled(&self) -> u32 {
                self.0
            }
        }

        fn main() {
            println!("{}", Square(2).scaled());
        }
        "#,
        rustc: "method `scaled` has 1 parameter but the declaration in trait `Shape::scaled` has 2",
        @r#"
    Error: no method `scaled` found for struct `crate::Square` in the current scope
        ╭─[ main.rs:14:30 ]
        │
     14 │     println!("{}", Square(2).scaled());
        │                              ───┬──
        │                                 ╰──── unresolved name
        │
        ├─[ main.rs:14:30 ]
        │
      8 │     fn scaled(&self) -> u32 {
        │        ───┬── ──┬──
        │           ╰────────── method `scaled` from trait `crate::Shape` is unavailable:
        │                 │
        │                 ╰──── method `scaled` has 1 parameter but the declaration in trait `Shape::scaled` has 2
        │
        ├─[ main.rs:14:30 ]
        │
      2 │     fn scaled(&self, by: u32) -> u32;
        │               ───────┬──────
        │                      ╰──────── trait requires 2 parameters
    ────╯
    "#
    );
}

#[test]
fn impl_method_with_another_argument_type() {
    assert_error!(
        r#"
        trait Shape {
            fn scaled(&self, by: u32) -> u32;
        }

        struct Square(u32);

        impl Shape for Square {
            fn scaled(&self, by: u64) -> u32 {
                self.0 * by as u32
            }
        }

        fn main() {
            println!("{}", Square(2).scaled(3));
        }
        "#,
        rustc: "has an incompatible type for trait",
        @r#"
    Error: no method `scaled` found for struct `crate::Square` in the current scope
        ╭─[ main.rs:14:30 ]
        │
     14 │     println!("{}", Square(2).scaled(3));
        │                              ───┬──
        │                                 ╰──── unresolved name
        │
        ├─[ main.rs:14:30 ]
        │
      8 │     fn scaled(&self, by: u64) -> u32 {
        │        ───┬──            ─┬─
        │           ╰─────────────────── method `scaled` from trait `crate::Shape` is unavailable:
        │                           │
        │                           ╰─── method `scaled` has an incompatible type for trait: expected `u32`, found `u64`
        │
        ├─[ main.rs:14:30 ]
        │
      2 │     fn scaled(&self, by: u32) -> u32;
        │                          ─┬─
        │                           ╰─── type in trait
    ────╯
    "#
    );
}

#[test]
fn impl_method_with_another_return_type() {
    assert_error!(
        r#"
        trait Shape {
            fn area(&self) -> u32;
        }

        struct Square(u64);

        impl Shape for Square {
            fn area(&self) -> u64 {
                self.0 * self.0
            }
        }

        fn main() {
            println!("{}", Square(2).area());
        }
        "#,
        rustc: "method `area` has an incompatible type for trait",
        @r#"
    Error: no method `area` found for struct `crate::Square` in the current scope
        ╭─[ main.rs:14:30 ]
        │
     14 │     println!("{}", Square(2).area());
        │                              ──┬─
        │                                ╰─── unresolved name
        │
        ├─[ main.rs:14:30 ]
        │
      8 │     fn area(&self) -> u64 {
        │        ──┬─           ─┬─
        │          ╰───────────────── method `area` from trait `crate::Shape` is unavailable:
        │                        │
        │                        ╰─── method `area` has an incompatible type for trait: expected `u32`, found `u64`
        │
        ├─[ main.rs:14:30 ]
        │
      2 │     fn area(&self) -> u32;
        │                       ─┬─
        │                        ╰─── type in trait
    ────╯
    "#
    );
}

#[test]
fn impl_method_with_another_receiver_type() {
    assert_error!(
        r#"
        trait Shape {
            fn area(&self) -> u32;
        }

        struct Square(u32);

        impl Shape for Square {
            fn area(&mut self) -> u32 {
                self.0 * self.0
            }
        }

        fn main() {
            let mut square = Square(2);
            println!("{}", square.area());
        }
        "#,
        rustc: "method `area` has an incompatible type for trait",
        @r#"
    Error: no method `area` found for struct `crate::Square` in the current scope
        ╭─[ main.rs:15:27 ]
        │
     15 │     println!("{}", square.area());
        │                           ──┬─
        │                             ╰─── unresolved name
        │
        ├─[ main.rs:15:27 ]
        │
      8 │     fn area(&mut self) -> u32 {
        │        ──┬─ ────┬────
        │          ╰───────────── method `area` from trait `crate::Shape` is unavailable:
        │                 │
        │                 ╰────── method `area` has an incompatible type for trait: expected `&crate::Square`, found `&mut crate::Square`
        │
        ├─[ main.rs:15:27 ]
        │
      2 │     fn area(&self) -> u32;
        │             ──┬──
        │               ╰──── type in trait
    ────╯
    "#
    );
}

#[test]
fn impl_method_with_a_type_other_than_the_associated_type() {
    assert_error!(
        r#"
        trait Shape {
            type Unit;
            fn area(&self) -> Self::Unit;
        }

        struct Square<T>(T);

        impl<T: Copy> Shape for Square<T> {
            type Unit = T;
            fn area(&self) -> u32 {
                1
            }
        }

        fn main() {
            println!("{}", Square(2u8).area());
        }
        "#,
        rustc: "method `area` has an incompatible type for trait",
        @r#"
    Error: no method `area` found for struct `crate::Square<u8>` in the current scope
        ╭─[ main.rs:16:32 ]
        │
     16 │     println!("{}", Square(2u8).area());
        │                                ──┬─
        │                                  ╰─── unresolved name
        │
        ├─[ main.rs:16:32 ]
        │
     10 │     fn area(&self) -> u32 {
        │        ──┬─           ─┬─
        │          ╰───────────────── method `area` from trait `crate::Shape` is unavailable:
        │                        │
        │                        ╰─── method `area` has an incompatible type for trait: expected `T`, found `u32`
        │
        ├─[ main.rs:16:32 ]
        │
      3 │     fn area(&self) -> Self::Unit;
        │                       ─────┬────
        │                            ╰────── type in trait
    ────╯
    "#
    );
}

#[test]
fn unsafe_impl_method_for_a_safe_trait_method() {
    assert_error!(
        r#"
        trait Shape {
            fn area(&self) -> u32;
        }

        struct Square(u32);

        impl Shape for Square {
            unsafe fn area(&self) -> u32 {
                self.0 * self.0
            }
        }

        fn main() {
            println!("{}", unsafe { Square(2).area() });
        }
        "#,
        rustc: "method `area` has an incompatible type for trait",
        @r#"
    Error: no method `area` found for struct `crate::Square` in the current scope
        ╭─[ main.rs:14:39 ]
        │
     14 │     println!("{}", unsafe { Square(2).area() });
        │                                       ──┬─
        │                                         ╰─── unresolved name
        │
        ├─[ main.rs:14:39 ]
        │
      8 │     unsafe fn area(&self) -> u32 {
        │               ──┬─
        │                 ╰─── method `area` from trait `crate::Shape` is unavailable:
        │                 │
        │                 ╰─── method `area` has an incompatible type for trait: expected `fn(&crate::Square) -> u32`, found `unsafe fn(&crate::Square) -> u32`
        │
        ├─[ main.rs:14:39 ]
        │
      2 │     fn area(&self) -> u32;
        │        ──┬─
        │          ╰─── type in trait
    ────╯
    "#
    );
}

#[test]
fn impl_method_with_a_bound_the_trait_method_does_not_have() {
    assert_error!(
        r#"
        trait Shape {
            fn scaled<T>(&self, by: T) -> u32;
        }

        struct Square(u32);

        impl Shape for Square {
            fn scaled<T: Copy>(&self, by: T) -> u32 {
                self.0
            }
        }

        fn main() {
            println!("{}", Square(2).scaled(1u8));
        }
        "#,
        rustc: "impl has stricter requirements than trait",
        @r#"
    Error: no method `scaled` found for struct `crate::Square` in the current scope
        ╭─[ main.rs:14:30 ]
        │
     14 │     println!("{}", Square(2).scaled(1u8));
        │                              ───┬──
        │                                 ╰──── unresolved name
        │
        ├─[ main.rs:14:30 ]
        │
      8 │     fn scaled<T: Copy>(&self, by: T) -> u32 {
        │        ───┬──    ──┬─
        │           ╰──────────── method `scaled` from trait `crate::Shape` is unavailable:
        │                    │
        │                    ╰─── impl has stricter requirements than trait: extra requirement `T: core::marker::Copy`
        │
        ├─[ main.rs:14:30 ]
        │
      2 │     fn scaled<T>(&self, by: T) -> u32;
        │        ───┬──
        │           ╰──── definition of `scaled` from trait
    ────╯
    "#
    );
}

#[test]
fn impl_method_with_lifetime_parameters_unlike_the_trait_method() {
    assert_error!(
        r#"
        trait Shape {
            fn name<'a>() -> &'a str;
        }

        struct Square;

        impl Shape for Square {
            fn name() -> &'static str {
                "square"
            }
        }

        fn main() {
            println!("{}", Square::name());
        }
        "#,
        rustc: "lifetime parameters or bounds on associated function `name` do not match the trait declaration",
        @r#"
    Error: cannot find `name` in `crate::Square`
        ╭─[ main.rs:14:28 ]
        │
     14 │     println!("{}", Square::name());
        │                            ──┬─
        │                              ╰─── not found
        │
        ├─[ main.rs:14:28 ]
        │
      8 │     fn name() -> &'static str {
        │        ──┬─
        │          ╰─── associated function `name` from trait `crate::Shape` is unavailable:
        │          │
        │          ╰─── lifetime parameters or bounds on associated function `name` do not match the trait declaration
        │
        ├─[ main.rs:14:28 ]
        │
      2 │     fn name<'a>() -> &'a str;
        │             ─┬
        │              ╰── lifetimes in impl do not match this associated function in trait
    ────╯
    "#
    );
}

#[test]
fn impl_const_with_another_type() {
    assert_error!(
        r#"
        trait Shape {
            const SIDES: u32;
        }

        struct Square;

        impl Shape for Square {
            const SIDES: u64 = 4;
        }

        fn main() {
            println!("{}", Square::SIDES);
        }
        "#,
        rustc: "implemented const `SIDES` has an incompatible type for trait",
        @r#"
    Error: cannot find `SIDES` in `crate::Square`
        ╭─[ main.rs:12:28 ]
        │
     12 │     println!("{}", Square::SIDES);
        │                            ──┬──
        │                              ╰──── not found
        │
        ├─[ main.rs:12:28 ]
        │
      8 │     const SIDES: u64 = 4;
        │           ──┬──  ─┬─
        │             ╰───────── associated const `SIDES` from trait `crate::Shape` is unavailable:
        │                   │
        │                   ╰─── implemented const `SIDES` has an incompatible type for trait: expected `u32`, found `u64`
        │
        ├─[ main.rs:12:28 ]
        │
      2 │     const SIDES: u32;
        │                  ─┬─
        │                   ╰─── type in trait
    ────╯
    "#
    );
}

#[test]
fn impl_associated_type_without_the_bound_the_trait_requires() {
    assert_error!(
        r#"
        trait Shape {
            type Unit: Copy;
            fn area(&self) -> u32;
        }

        struct Meters;

        struct Square(u32);

        impl Shape for Square {
            type Unit = Meters;
            fn area(&self) -> u32 {
                self.0 * self.0
            }
        }

        fn main() {
            println!("{}", Square(2).area());
        }
        "#,
        rustc: "the trait bound `Meters: Copy` is not satisfied",
        @r#"
    Error: the method `area` exists for struct `crate::Square`, but its trait bounds were not satisfied
        ╭─[ main.rs:18:30 ]
        │
     18 │     println!("{}", Square(2).area());
        │                              ──┬─
        │                                ╰─── method cannot be called due to unsatisfied trait bounds
        │
        ├─[ main.rs:18:30 ]
        │
     12 │     fn area(&self) -> u32 {
        │        ──┬─
        │          ╰─── method `area` from trait `crate::Shape` is unavailable:
        │
        ├─[ main.rs:18:30 ]
        │
     11 │     type Unit = Meters;
        │                 ───┬──
        │                    ╰──── the trait bound `crate::Meters: core::marker::Copy` is not satisfied
        │
        ├─[ main.rs:18:30 ]
        │
      2 │     type Unit: Copy;
        │                ──┬─
        │                  ╰─── required by this bound in trait `Shape`
    ────╯
    "#
    );
}

#[test]
fn generic_impl_associated_type_without_the_bound_the_trait_requires() {
    assert_error!(
        r#"
        trait Shape {
            type Unit: Copy;
            fn area(&self) -> u32;
        }

        struct Square<T>(T);

        impl<T> Shape for Square<T> {
            type Unit = T;
            fn area(&self) -> u32 {
                4
            }
        }

        fn main() {
            println!("{}", Square(2).area());
        }
        "#,
        rustc: "the trait bound `T: Copy` is not satisfied",
        @r#"
    Error: the method `area` exists for struct `crate::Square<_integer_>`, but its trait bounds were not satisfied
        ╭─[ main.rs:16:30 ]
        │
     16 │     println!("{}", Square(2).area());
        │                              ──┬─
        │                                ╰─── method cannot be called due to unsatisfied trait bounds
        │
        ├─[ main.rs:16:30 ]
        │
     10 │     fn area(&self) -> u32 {
        │        ──┬─
        │          ╰─── method `area` from trait `crate::Shape` is unavailable:
        │
        ├─[ main.rs:16:30 ]
        │
      9 │     type Unit = T;
        │                 ┬
        │                 ╰── the trait bound `T: core::marker::Copy` is not satisfied
        │
        ├─[ main.rs:16:30 ]
        │
      2 │     type Unit: Copy;
        │                ──┬─
        │                  ╰─── required by this bound in trait `Shape`
    ────╯
    "#
    );
}

#[test]
fn impl_without_an_impl_of_the_supertrait() {
    assert_error!(
        r#"
        trait Named {}

        trait Shape: Named {
            fn area(&self) -> u32;
        }

        struct Square(u32);

        impl Shape for Square {
            fn area(&self) -> u32 {
                self.0 * self.0
            }
        }

        fn main() {
            println!("{}", Square(2).area());
        }
        "#,
        rustc: "the trait bound `Square: Named` is not satisfied",
        @r#"
    Error: the method `area` exists for struct `crate::Square`, but its trait bounds were not satisfied
        ╭─[ main.rs:16:30 ]
        │
     16 │     println!("{}", Square(2).area());
        │                              ──┬─
        │                                ╰─── method cannot be called due to unsatisfied trait bounds
        │
        ├─[ main.rs:16:30 ]
        │
     10 │     fn area(&self) -> u32 {
        │        ──┬─
        │          ╰─── method `area` from trait `crate::Shape` is unavailable:
        │
        ├─[ main.rs:16:30 ]
        │
      9 │ impl Shape for Square {
        │      ──┬──
        │        ╰──── the trait bound `crate::Square: crate::Named` is not satisfied
        │
        ├─[ main.rs:16:30 ]
        │
      3 │ trait Shape: Named {
        │              ──┬──
        │                ╰──── required by this bound in trait `Shape`
    ────╯
    "#
    );
}

#[test]
fn safe_impl_method_for_an_unsafe_trait_method() {
    assert_error!(
        r#"
        trait Shape {
            unsafe fn area(&self) -> u32;
        }

        struct Square(u32);

        impl Shape for Square {
            fn area(&self) -> u32 {
                self.0 * self.0
            }
        }

        fn main() {
            println!("{}", unsafe { Square(2).area() });
        }
        "#,
        rustc: "method `area` has an incompatible type for trait",
        @r#"
    Error: no method `area` found for struct `crate::Square` in the current scope
        ╭─[ main.rs:14:39 ]
        │
     14 │     println!("{}", unsafe { Square(2).area() });
        │                                       ──┬─
        │                                         ╰─── unresolved name
        │
        ├─[ main.rs:14:39 ]
        │
      8 │     fn area(&self) -> u32 {
        │        ──┬─
        │          ╰─── method `area` from trait `crate::Shape` is unavailable:
        │          │
        │          ╰─── method `area` has an incompatible type for trait: expected `unsafe fn(&crate::Square) -> u32`, found `fn(&crate::Square) -> u32`
        │
        ├─[ main.rs:14:39 ]
        │
      2 │     unsafe fn area(&self) -> u32;
        │               ──┬─
        │                 ╰─── type in trait
    ────╯
    "#
    );
}
