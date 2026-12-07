//! `dyn Trait`: the type, the rules a trait has to satisfy to become one, and the dispatch.

use crate::{assert_body, assert_error, runner::assert_output};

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
        rustc: "the trait `Tr` is not dyn compatible",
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
        rustc: ok,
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
        rustc: "the trait `Tr` is not dyn compatible",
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
        rustc: "the trait `Tr` is not dyn compatible",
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
        rustc: "the value of the associated type `A` in `Tr` must be specified",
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
        rustc: "associated type `A` not found for `Tr`",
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
        rustc: "only auto traits can be used as additional traits in a trait object",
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
        rustc: "the value of the associated type `A` in `Tr` must be specified",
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
        rustc: "the value of the associated type `A` in `Tr` must be specified",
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
        rustc: "ambiguous associated type `A` in bounds of `Tr3`",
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

/// A trait object implements its own trait: that is what its vtable is for. `?Sized` is
/// needed because a trait object has no size.
#[test]
fn satisfies_its_own_trait_bound() {
    assert_output(
        r#"
        trait Tr {
            fn f(&self);
        }

        fn want<T: Tr + ?Sized>() {
            println!("{}", 1);
        }

        fn main() {
            want::<dyn Tr>();
        }
        "#,
        "1",
    );
}

#[test]
fn satisfies_supertrait_bound() {
    assert_output(
        r#"
        trait Base {
            fn base(&self);
        }

        trait Sub: Base {
            fn sub(&self);
        }

        fn want<T: Base + ?Sized>() {
            println!("{}", 1);
        }

        fn main() {
            want::<dyn Sub>();
        }
        "#,
        "1",
    );
}

/// `impl Debug for dyn Error` is an ordinary impl written for the trait object like any
/// other type, so a bound on an unrelated trait is answered by the impl search as usual.
#[test]
fn satisfies_bound_through_an_impl_written_for_the_trait_object() {
    assert_output(
        r#"
        trait Tr {
            fn f(&self);
        }

        trait Other {
            fn g(&self);
        }

        impl Other for dyn Tr {
            fn g(&self) {
                println!("{}", 7);
            }
        }

        fn want<T: Other + ?Sized>() {
            println!("{}", 1);
        }

        fn main() {
            want::<dyn Tr>();
        }
        "#,
        "1",
    );
}

/// There is no `impl Tr for dyn Tr` to read an associated type off, so the projection is
/// answered by the binding the trait object was written with.
#[test]
fn associated_type_resolves_to_its_binding() {
    assert_output(
        r#"
        trait Tr {
            type A;
            fn f(&self);
        }

        fn id<T: Tr + ?Sized>(x: <T as Tr>::A) -> <T as Tr>::A {
            x
        }

        fn main() {
            println!("{}", id::<dyn Tr<A = u32>>(5));
        }
        "#,
        "5",
    );
}

#[test]
fn refuses_trait_object_for_a_sized_parameter() {
    assert_error!(
        r#"
        trait Tr {
            fn f(&self);
        }

        fn want<T: Tr>() {
            println!("{}", 1);
        }

        fn main() {
            want::<dyn Tr>();
        }
        "#,
        rustc: "the size for values of type `dyn Tr` cannot be known at compilation time",
        @"
    Error: the size for values of type `dyn crate::Tr` cannot be known at compilation time
        ╭─[ main.rs:10:9 ]
        │
     10 │     want::<dyn Tr>();
        │         ─────┬────
        │              ╰────── doesn't have a size known at compile-time
        │
        ├─[ main.rs:10:9 ]
        │
      5 │ fn want<T: Tr>() {
        │         ┬
        │         ╰── trait bound introduced here
    ────╯
    "
    );
}

#[test]
fn refuses_trait_object_for_an_unrelated_trait_bound() {
    assert_error!(
        r#"
        trait Tr {
            fn f(&self);
        }

        trait Other {
            fn g(&self);
        }

        fn want<T: Other + ?Sized>() {
            println!("{}", 1);
        }

        fn main() {
            want::<dyn Tr>();
        }
        "#,
        rustc: "the trait bound `dyn Tr: Other` is not satisfied",
        @"
    Error: the trait bound `dyn crate::Tr: crate::Other` is not satisfied
        ╭─[ main.rs:14:9 ]
        │
     14 │     want::<dyn Tr>();
        │         ─────┬────
        │              ╰────── unsatisfied trait bound
        │
        ├─[ main.rs:14:9 ]
        │
      9 │ fn want<T: Other + ?Sized>() {
        │            ──┬──
        │              ╰──── trait bound introduced here
        │
     14 │     want::<dyn Tr>();
        │         ─────┬────
        │              ╰────── trait `crate::Other` is not implemented for trait object `dyn crate::Tr`
    ────╯
    "
    );
}

#[test]
fn refuses_unsizing_a_type_that_does_not_implement_the_trait() {
    assert_error!(
        r#"
        trait Print {
            fn print(&self);
        }

        struct S;

        fn main() {
            let s = S;
            let _x = &s as &dyn Print;
        }
        "#,
        rustc: "the trait bound `S: Print` is not satisfied",
        @"
    Error: the trait bound `crate::S: crate::Print` is not satisfied
       ╭─[ main.rs:9:17 ]
       │
     9 │     let _x = &s as &dyn Print;
       │                 ─┬ ─────┬────
       │                  ╰───────────── unsatisfied trait bound
       │                  │      │
       │                  │      ╰────── trait bound introduced here
       │                  │
       │                  ╰───────────── trait `crate::Print` is not implemented for struct `crate::S`
    ───╯
    "
    );
}

/// The data pointer has to be the whole value, with the vtable as the only metadata, so
/// there is nowhere to put a slice's length as well.
#[test]
fn refuses_unsizing_an_already_unsized_source() {
    assert_error!(
        r#"
        trait Print {
            fn print(&self);
        }

        impl Print for [u8] {
            fn print(&self) {}
        }

        fn main() {
            let a = [1u8, 2];
            let s = &a as &[u8];
            let _x = s as &dyn Print;
        }
        "#,
        rustc: "the size for values of type `[u8]` cannot be known at compilation time",
        @"
    Error: unable to cast from type `&[u8]` to type `&dyn crate::Print`
        ╭─[ main.rs:12:16 ]
        │
     12 │     let _x = s as &dyn Print;
        │                ─┬
        │                 ╰── only a sized type can be coerced to a trait object
    ────╯
    "
    );
}

#[test]
fn refuses_trait_upcasting() {
    assert_error!(
        r#"
        trait Base {
            fn base(&self);
        }

        trait Sub: Base {
            fn sub(&self);
        }

        struct S;

        impl Base for S {
            fn base(&self) {}
        }

        impl Sub for S {
            fn sub(&self) {}
        }

        fn main() {
            let s = S;
            let a = &s as &dyn Sub;
            let _b = a as &dyn Base;
        }
        "#,
        rustc: ok,
        @"
    Error: unsupported trait upcasting between trait objects
        ╭─[ main.rs:22:16 ]
        │
     22 │     let _b = a as &dyn Base;
        │                ─┬
        │                 ╰── unsupported
    ────╯
    "
    );
}

/// A cast's requirement does not travel on to be verified per instantiation the way an
/// item's own bounds do, so inside a generic body it has to be decidable where it is written.
#[test]
fn refuses_unsizing_a_parameter_with_no_bound() {
    assert_error!(
        r#"
        trait Print {
            fn print(&self);
        }

        struct S;

        fn erase<T>(x: &T) -> &dyn Print {
            x as &dyn Print
        }

        fn main() {
            let s = S;
            let _d = erase(&s);
        }
        "#,
        rustc: "the trait bound `T: Print` is not satisfied",
        @"
    Error: the trait bound `T: crate::Print` is not satisfied
       ╭─[ main.rs:8:7 ]
       │
     8 │     x as &dyn Print
       │       ─┬ ─────┬────
       │        ╰───────────── unsatisfied trait bound
       │               │
       │               ╰────── trait object introduced here
    ───╯
    "
    );
}

/// A method call on a trait object receiver resolves to the trait's own declaration, and
/// lowers to a vtable slot rather than to a named function. Slots 0 to 2 are the header
/// (`drop_in_place`, size, align), so the trait's first method is slot 3.
#[test]
fn method_call_lowers_to_a_vtable_slot() {
    assert_body!(
        r#"
        trait Print {
            fn print(&self);
            fn also(&self);
        }

        fn show(x: &dyn Print) {
            x.also();
        }

        fn main() {}
        "#,
        "show",
        @"
    fn show(x: &dyn crate::Print) -> () {
        let _return: ();
        let _low1: ();

        {
            _low1 = vtable[4](x);
            drop _low1;
        }
        drop x;
    }
    "
    );
}

/// Supertrait methods share the trait object's vtable, after the principal trait's own.
#[test]
fn supertrait_method_gets_its_own_slot() {
    assert_body!(
        r#"
        trait Base {
            fn base(&self);
        }

        trait Sub: Base {
            fn sub(&self);
        }

        fn show(x: &dyn Sub) {
            x.base();
        }

        fn main() {}
        "#,
        "show",
        @"
    fn show(x: &dyn crate::Sub) -> () {
        let _return: ();
        let _low1: ();

        {
            _low1 = vtable[4](x);
            drop _low1;
        }
        drop x;
    }
    "
    );
}

/// `where Self: Sized` keeps a method out of the vtable, so it is not among the methods a
/// trait object receiver can call.
#[test]
fn refuses_a_method_excluded_by_sized() {
    assert_body!(
        r#"
        trait Tr {
            fn ok(&self);
            fn only_sized(&self)
            where
                Self: Sized,
            {
            }
        }

        fn show(x: &dyn Tr) {
            x.only_sized();
        }

        fn main() {}
        "#,
        "show",
        @"
    Error: no method `only_sized` found for type `&dyn crate::Tr` in the current scope
        ╭─[ main.rs:11:7 ]
        │
     11 │     x.only_sized();
        │       ─────┬────
        │            ╰────── unresolved name
    ────╯
    "
    );
}

#[test]
fn dispatches_to_the_erased_type() {
    assert_output(
        r#"
        trait Print {
            fn print(&self);
        }

        struct A;
        struct B;

        impl Print for A {
            fn print(&self) {
                println!("{}", 1);
            }
        }

        impl Print for B {
            fn print(&self) {
                println!("{}", 2);
            }
        }

        fn show(x: &dyn Print) {
            x.print();
        }

        fn main() {
            let a = A;
            let b = B;
            show(&a as &dyn Print);
            show(&b as &dyn Print);
        }
        "#,
        "
        1
        2
        ",
    );
}

#[test]
fn dispatches_a_mutating_method() {
    assert_output(
        r#"
        trait Bump {
            fn bump(&mut self);
            fn get(&self) -> u32;
        }

        struct C {
            n: u32,
        }

        impl Bump for C {
            fn bump(&mut self) {
                self.n = self.n + 1;
            }

            fn get(&self) -> u32 {
                self.n
            }
        }

        fn go(x: &mut dyn Bump) {
            x.bump();
            x.bump();
        }

        fn main() {
            let mut c = C { n: 5 };
            go(&mut c as &mut dyn Bump);
            println!("{}", c.get());
        }
        "#,
        "7",
    );
}

/// A trait object's vtable holds whichever body runs for the erased type: the trait's own
/// default, or the impl's override.
#[test]
fn dispatches_a_default_method_and_its_override() {
    assert_output(
        r#"
        trait Tr {
            fn f(&self) {
                println!("{}", 10);
            }
        }

        struct A;
        struct B;

        impl Tr for A {}

        impl Tr for B {
            fn f(&self) {
                println!("{}", 20);
            }
        }

        fn show(x: &dyn Tr) {
            x.f();
        }

        fn main() {
            let a = A;
            let b = B;
            show(&a as &dyn Tr);
            show(&b as &dyn Tr);
        }
        "#,
        "
        10
        20
        ",
    );
}

#[test]
fn dispatches_a_supertrait_method() {
    assert_output(
        r#"
        trait Base {
            fn base(&self);
        }

        trait Sub: Base {
            fn sub(&self);
        }

        struct S;

        impl Base for S {
            fn base(&self) {
                println!("{}", 1);
            }
        }

        impl Sub for S {
            fn sub(&self) {
                println!("{}", 2);
            }
        }

        fn show(x: &dyn Sub) {
            x.base();
            x.sub();
        }

        fn main() {
            let s = S;
            show(&s as &dyn Sub);
        }
        "#,
        "
        1
        2
        ",
    );
}

#[test]
fn dispatches_a_method_returning_an_associated_type() {
    assert_output(
        r#"
        trait Tr {
            type A;
            fn get(&self) -> Self::A;
        }

        struct S;

        impl Tr for S {
            type A = u32;

            fn get(&self) -> u32 {
                42
            }
        }

        fn show(x: &dyn Tr<A = u32>) {
            println!("{}", x.get());
        }

        fn main() {
            let s = S;
            show(&s as &dyn Tr<A = u32>);
        }
        "#,
        "42",
    );
}

/// The body is analysed once with `T` as parameter, so the vtable is built by the substitution
/// each call site makes rather than by lowering.
#[test]
fn builds_the_vtable_per_instantiation() {
    assert_output(
        r#"
        trait Print {
            fn print(&self);
        }

        struct A;
        struct B;

        impl Print for A {
            fn print(&self) {
                println!("{}", 1);
            }
        }

        impl Print for B {
            fn print(&self) {
                println!("{}", 2);
            }
        }

        fn show<T: Print>(x: &T) {
            let d = x as &dyn Print;
            d.print();
        }

        fn main() {
            let a = A;
            let b = B;
            show(&a);
            show(&b);
        }
        "#,
        "
        1
        2
        ",
    );
}

/// `&*x` takes the trait object apart and puts it back together: the vtable the place was
/// reached through is the vtable the new reference carries.
#[test]
fn reborrows_a_trait_object() {
    assert_output(
        r#"
        trait Print {
            fn print(&self);
        }

        struct S;

        impl Print for S {
            fn print(&self) {
                println!("{}", 1);
            }
        }

        fn main() {
            let s = S;
            let x = &s as &dyn Print;
            let y = &*x;
            y.print();
        }
        "#,
        "1",
    );
}

/// A reference to a trait object is two words: the data pointer and the vtable pointer.
#[test]
fn a_trait_object_reference_is_wide() {
    assert_output(
        r#"
        trait Tr {
            fn f(&self);
        }

        fn main() {
            println!("{}", core::mem::size_of::<&dyn Tr>());
            println!("{}", core::mem::size_of::<&u32>());
        }
        "#,
        "
        16
        8
        ",
    );
}

/// A raw pointer to a trait object is formed the same way, and casting it back to a thin
/// pointer drops the vtable.
#[test]
fn raw_pointer_to_a_trait_object() {
    assert_output(
        r#"
        trait Print {
            fn print(&self);
        }

        struct S {
            n: u32,
        }

        impl Print for S {
            fn print(&self) {
                println!("{}", self.n);
            }
        }

        fn main() {
            let s = S { n: 3 };
            let wide = &s as *const dyn Print;
            let thin = wide as *const S;
            unsafe {
                println!("{}", (*thin).n);
            }
        }
        "#,
        "3",
    );
}

/// An associated type implements what its declaration says, and is sized
/// unless the declaration says otherwise. That is all that is known about
/// `T::Out` here, and it is enough to make a trait object of it.
#[test]
fn coerces_an_associated_type_to_a_trait_object_by_its_declared_bounds() {
    assert_output(
        r#"
        trait Print {
            fn print(&self);
        }
        impl Print for u32 {
            fn print(&self) {
                println!("{}", *self);
            }
        }
        impl Print for bool {
            fn print(&self) {
                println!("{}", *self);
            }
        }

        trait Source {
            type Out: Print;
            fn get(&self) -> Self::Out;
        }
        impl Source for u8 {
            type Out = u32;
            fn get(&self) -> u32 {
                *self as u32 + 100
            }
        }
        impl Source for () {
            type Out = bool;
            fn get(&self) -> bool {
                true
            }
        }

        fn show<T: Source>(source: &T) {
            let out = source.get();
            let object: &dyn Print = &out;
            object.print();
        }

        fn main() {
            show(&1_u8);
            show(&());
        }
        "#,
        "
        101
        true
        ",
    );
}

/// An associated type that opts out of `Sized` cannot become a trait object.
#[test]
fn refuses_unsizing_an_associated_type_that_may_be_unsized() {
    assert_error!(
        r#"
        trait Print {
            fn print(&self);
        }
        trait Source {
            type Out: Print + ?Sized;
            fn get(&self) -> &Self::Out;
        }
        impl Print for str {
            fn print(&self) {}
        }
        impl Source for u8 {
            type Out = str;
            fn get(&self) -> &str {
                "text"
            }
        }
        fn show<T: Source>(source: &T) {
            let object: &dyn Print = source.get();
            object.print();
        }
        fn main() {
            show(&1_u8);
        }
        "#,
        rustc: "the size for values of type `<T as Source>::Out` cannot be known at compilation time",
        @"
    Error: type mismatch: expected `&dyn crate::Print`, provided `&<T as crate::Source>::Out`
        ╭─[ main.rs:18:30 ]
        │
     18 │     let object: &dyn Print = source.get();
        │                 ─────┬────   ──────┬─────
        │                      │             ╰─────── type mismatch
        │                      │
        │                      ╰───────────────────── expected due to this
        │
        │ Note: unable to cast from type `&<T as crate::Source>::Out` to type `&dyn crate::Print`
    ────╯
    "
    );
}

/// The type of `item` is still for a pending obligation to say when `&item` is passed on:
/// it is `D`, which coerces to the trait object, rather than the trait object itself.
#[test]
fn coerces_an_iterator_item_to_a_trait_object() {
    assert_output(
        r#"
        trait Print {
            fn print(&self);
        }

        impl Print for u32 {
            fn print(&self) {
                println!("{}", *self);
            }
        }

        impl<T: Print> Print for &T {
            fn print(&self) {
                (**self).print();
            }
        }

        fn show(x: &dyn Print) {
            x.print();
        }

        fn show_all<D, I>(items: I)
        where
            D: Print,
            I: IntoIterator<Item = D>,
        {
            for item in items {
                show(&item);
                let x: &dyn Print = &item;
                x.print();
            }
        }

        fn main() {
            let a = [1_u32, 2];
            show_all(&a);
            show_all(a.iter());
        }
        "#,
        "
        1
        1
        2
        2
        1
        1
        2
        2
        ",
    );
}

/// Every coercion site reaches a trait object without an `as`: an argument, an ascribed
/// `let`, and the expression a block hands back.
#[test]
fn coerces_to_a_trait_object_implicitly() {
    assert_output(
        r#"
        trait Print {
            fn print(&self);
        }

        struct S;

        impl Print for S {
            fn print(&self) {
                println!("{}", 1);
            }
        }

        fn show(x: &dyn Print) {
            x.print();
        }

        fn erase(s: &S) -> &dyn Print {
            s
        }

        fn main() {
            let s = S;
            show(&s);
            let x: &dyn Print = &s;
            x.print();
            erase(&s).print();
        }
        "#,
        "
        1
        1
        1
        ",
    );
}

#[test]
fn coerces_a_mutable_reference_to_a_trait_object() {
    assert_output(
        r#"
        trait Bump {
            fn bump(&mut self);
            fn get(&self) -> u32;
        }

        struct C {
            n: u32,
        }

        impl Bump for C {
            fn bump(&mut self) {
                self.n = self.n + 1;
            }

            fn get(&self) -> u32 {
                self.n
            }
        }

        fn go(x: &mut dyn Bump) {
            x.bump();
        }

        fn main() {
            let mut c = C { n: 1 };
            go(&mut c);
            println!("{}", c.get());
        }
        "#,
        "2",
    );
}

/// A reference reaches a raw pointer to a trait object too, which is two coercions at once.
#[test]
fn coerces_a_reference_to_a_trait_object_pointer() {
    assert_output(
        r#"
        trait Print {
            fn print(&self);
        }

        struct S {
            n: u32,
        }

        impl Print for S {
            fn print(&self) {
                println!("{}", self.n);
            }
        }

        fn main() {
            let s = S { n: 4 };
            let p: *const dyn Print = &s;
            let thin = p as *const S;
            unsafe {
                println!("{}", (*thin).n);
            }
        }
        "#,
        "4",
    );
}

/// A shared reference never reaches a `&mut` trait object, so no coercion applies and the
/// type mismatch is reported.
#[test]
fn refuses_coercing_a_shared_reference_to_a_mutable_trait_object() {
    assert_error!(
        r#"
        trait Print {
            fn print(&self);
        }

        struct S;

        impl Print for S {
            fn print(&self) {}
        }

        fn show(x: &mut dyn Print) {
            x.print();
        }

        fn main() {
            let s = S;
            show(&s);
        }
        "#,
        rustc: [
            "mismatched types",
            "types differ in mutability",
        ],
        @"
    Error: type mismatch: expected `&mut dyn crate::Print`, provided `&crate::S`
        ╭─[ main.rs:17:10 ]
        │
     17 │     show(&s);
        │          ─┬
        │           ╰── type mismatch
    ────╯
    "
    );
}

/// The coercion does not apply, so the mismatch is reported -- and it carries the
/// reason the coercion was not available.
#[test]
fn refuses_coercing_a_type_that_does_not_implement_the_trait() {
    assert_error!(
        r#"
        trait Print {
            fn print(&self);
        }

        struct S;

        fn show(x: &dyn Print) {
            x.print();
        }

        fn main() {
            let s = S;
            show(&s);
        }
        "#,
        rustc: "the trait bound `S: Print` is not satisfied",
        @"
    Error: type mismatch: expected `&dyn crate::Print`, provided `&crate::S`
        ╭─[ main.rs:13:10 ]
        │
     13 │     show(&s);
        │          ─┬
        │           ╰── type mismatch
        │
        │ Note 1: the trait bound `crate::S: crate::Print` is not satisfied
        │
        │ Note 2: trait `crate::Print` is not implemented for struct `crate::S`
    ────╯
    "
    );
}

#[test]
fn method_with_a_lifetime_parameter_is_called_through_a_trait_object() {
    assert_output(
        r#"
        trait Pick {
            fn pick<'a>(&self, x: &'a u32, y: &'a u32) -> &'a u32;
        }

        struct First;

        impl Pick for First {
            fn pick<'a>(&self, x: &'a u32, _y: &'a u32) -> &'a u32 {
                x
            }
        }

        fn main() {
            let pick: &dyn Pick = &First;
            println!("{}", pick.pick(&5, &6));
        }
        "#,
        "5",
    );
}
