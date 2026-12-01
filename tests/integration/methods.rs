use crate::{assert_error, runner::assert_output};

#[test]
fn normal_method_call() {
    assert_output(
        r#"
        struct S;
        impl S {
            fn foo(self, a: u32) -> u32 {
                a + 3
            }
        }

        fn main() {
            println!("{}", S.foo(2));
        }
        "#,
        "5",
    );
}

#[test]
fn fully_qualified_method_with_self() {
    assert_output(
        r#"
        struct S(u32);
        impl S {
            fn foo(self, a: u32) -> u32 {
                self.0 + a
            }
        }

        fn main() {
            println!("{}", S::foo(S(1), 2));
        }
        "#,
        "3",
    );
}

#[test]
fn method_call_without_receiver() {
    assert_error!(
        r#"
        struct S(u32);
        impl S {
            fn foo(a: u32) -> u32 {
                3 + a
            }
        }

        fn main() {
            println!("{}", S(1).foo(2));
        }
        "#,
        rustc: "no method named `foo` found for struct `S` in the current scope",
        @r#"
    Error: no method `foo` found for struct `crate::S` in the current scope
       ╭─[ main.rs:9:25 ]
       │
     9 │     println!("{}", S(1).foo(2));
       │                         ─┬─
       │                          ╰─── unresolved name
       │
       ├─[ main.rs:9:25 ]
       │
     3 │     fn foo(a: u32) -> u32 {
       │        ─┬─
       │         ╰─── method `foo` is unavailable: this is an associated function, not a method
    ───╯
    "#
    );
}

#[test]
fn not_enough_arguments() {
    assert_error!(
        r#"
        enum A {
            B,
        }
        impl A {
            fn foo(self, a: u32) -> u32 {
                self + 3 + a
            }
        }

        fn main() {
            println!("{}", A::B.foo());
        }
        "#,
        rustc: "this method takes 1 argument but 0 arguments were supplied",
        @r#"
    Error: invalid number of arguments: expected 1, provided 0
        ╭─[ main.rs:11:20 ]
        │
     11 │     println!("{}", A::B.foo());
        │                    ─────┬────
        │                         ╰────── invalid number of arguments
    ────╯
    "#
    );
}

#[test]
fn fully_qualified_method_with_self_missing_arg() {
    assert_error!(
        r#"
        struct S(u32);
        impl S {
            fn foo(self, a: u32) -> u32 {
                self.0 + a
            }
        }

        fn main() {
            println!("{}", S::foo(2));
        }
        "#,
        rustc: "this function takes 2 arguments but 1 argument was supplied",
        @r#"
    Error: invalid number of arguments: expected 2, provided 1
       ╭─[ main.rs:9:20 ]
       │
     9 │     println!("{}", S::foo(2));
       │                    ────┬────
       │                        ╰────── invalid number of arguments
    ───╯
    "#
    );
}

#[test]
fn missing_method() {
    assert_error!(
        r#"
        enum X {
            A,
        }

        fn main() {
            let x = X::A;
            x.func();
        }
        "#,
        rustc: "no method named `func` found for enum `X` in the current scope",
        @"
    Error: no method `func` found for enum `crate::X` in the current scope
       ╭─[ main.rs:7:7 ]
       │
     7 │     x.func();
       │       ──┬─
       │         ╰─── unresolved name
    ───╯
    "
    );
}

#[test]
fn method_without_self() {
    assert_error!(
        r#"
        enum X {
            A,
        }

        impl X {
            fn func() {}
        }

        fn main() {
            let x = X::A;
            x.func();
        }
        "#,
        rustc: "no method named `func` found for enum `X` in the current scope",
        @"
    Error: no method `func` found for enum `crate::X` in the current scope
        ╭─[ main.rs:11:7 ]
        │
     11 │     x.func();
        │       ──┬─
        │         ╰─── unresolved name
        │
        ├─[ main.rs:11:7 ]
        │
      6 │     fn func() {}
        │        ──┬─
        │          ╰─── method `func` is unavailable: this is an associated function, not a method
    ────╯
    "
    );
}

#[test]
fn associated_function() {
    assert_output(
        r#"
        #[derive(Debug)]
        struct S {
            value: u32,
        }
        impl S {
            fn new(value: u32) -> S {
                S { value }
            }
        }

        fn main() {
            let s = S::new(1);
            println!("{:?}", s);
        }
        "#,
        "S { value: 1 }",
    );
}

#[test]
fn method_called_on_wrong_self_type() {
    assert_error!(
        r#"
        struct S;
        struct T;
        impl S {
            fn f(&self) {
                println!("{}", 1);
            }
        }
        fn main() {
            T.f();
        }
        "#,
        rustc: "no method named `f` found for struct `T` in the current scope",
        @"
    Error: no method `f` found for struct `crate::T` in the current scope
       ╭─[ main.rs:9:7 ]
       │
     9 │     T.f();
       │       ┬
       │       ╰── unresolved name
    ───╯
    "
    );
}

#[test]
fn method_called_via_qself_on_wrong_self_type() {
    assert_error!(
        r#"
        struct S;
        struct T;
        impl S {
            fn f(&self) {
                println!("{}", 1);
            }
        }
        fn main() {
            S::f(&T);
        }
        "#,
        rustc: [
            "mismatched types",
            "expected `&S`, found `&T`",
        ],
        @"
    Error: type mismatch: expected `&crate::S`, provided `&crate::T`
       ╭─[ main.rs:9:10 ]
       │
     9 │     S::f(&T);
       │          ─┬
       │           ╰── type mismatch
    ───╯
    "
    );
}

#[test]
fn mutable_method_receiver_is_taken_by_reference() {
    assert_output(
        r#"
        struct Counter {
            value: u32,
        }

        impl Counter {
            fn bump(&mut self) {
                self.value = self.value + 1;
            }

            fn get(&self) -> u32 {
                self.value
            }
        }

        fn main() {
            let mut counter = Counter { value: 0 };
            counter.bump();
            counter.bump();
            println!("{}", counter.get());
        }
        "#,
        "2",
    );
}

#[test]
fn mutable_method_receiver_from_trait() {
    assert_output(
        r#"
        trait Bump {
            fn bump(&mut self);
        }

        struct Counter {
            value: u32,
        }

        impl Bump for Counter {
            fn bump(&mut self) {
                self.value = self.value + 1;
            }
        }

        fn main() {
            let mut counter = Counter { value: 5 };
            counter.bump();
            println!("{}", counter.value);
        }
        "#,
        "6",
    );
}

#[test]
fn method_call_failed_to_parse() {
    assert_error!(
        r#"
        struct S(u32);
        impl NotS {
            fn foo(a: u32) -> u32 {
                3 + a
            }
        }

        fn main() {
            println!("{}", S(1).foo(2));
        }
        "#,
        rustc: "no method named `foo` found for struct `S` in the current scope",
        @r#"
    Error: no method `foo` found for struct `crate::S` in the current scope
       ╭─[ main.rs:9:25 ]
       │
     9 │     println!("{}", S(1).foo(2));
       │                         ─┬─
       │                          ╰─── unresolved name
       │
       ├─[ main.rs:9:25 ]
       │
     2 │ impl NotS {
       │ ──┬─ ──┬─
       │   ╰──────── note: this impl failed to parse
       │        │
       │        ╰─── cannot find `NotS` in current scope
    ───╯
    "#
    );
}

// Only the first three failed impls are spelled out; the rest are summarized. The
// candidates are indexed per item name, so all four impls below have to define `foo`.
#[test]
fn method_call_failed_to_parse_over_cap() {
    assert_error!(
        r#"
        struct S(u32);

        impl MissingA {
            fn foo(&self) -> u32 {
                1
            }
        }

        impl MissingB {
            fn foo(&self) -> u32 {
                2
            }
        }

        impl MissingC {
            fn foo(&self) -> u32 {
                3
            }
        }

        impl MissingD {
            fn foo(&self) -> u32 {
                4
            }
        }

        fn main() {
            println!("{}", S(1).foo());
        }
        "#,
        rustc: "no method named `foo` found for struct `S` in the current scope",
        @r#"
    Error: no method `foo` found for struct `crate::S` in the current scope
        ╭─[ main.rs:28:25 ]
        │
     28 │     println!("{}", S(1).foo());
        │                         ─┬─
        │                          ╰─── unresolved name
        │
        ├─[ main.rs:28:25 ]
        │
      3 │ impl MissingA {
        │ ──┬─ ────┬───
        │   ╰──────────── note: this impl failed to parse
        │          │
        │          ╰───── cannot find `MissingA` in current scope
        │
      9 │ impl MissingB {
        │ ──┬─ ────┬───
        │   ╰──────────── note: this impl failed to parse
        │          │
        │          ╰───── cannot find `MissingB` in current scope
        │
     15 │ impl MissingC {
        │ ──┬─ ────┬───
        │   ╰──────────── note: this impl failed to parse
        │          │
        │          ╰───── cannot find `MissingC` in current scope
        │
        │ Note: 1 more matching impl failed to parse
    ────╯
    "#
    );
}

// A failed impl is only mentioned when it defines an item of the name being looked up.
#[test]
fn method_call_unrelated_failed_impl_not_shown() {
    assert_error!(
        r#"
        struct S(u32);

        impl MissingA {
            fn bar(&self) -> u32 {
                1
            }
        }

        fn main() {
            println!("{}", S(1).foo());
        }
        "#,
        rustc: "no method named `foo` found for struct `S` in the current scope",
        @r#"
    Error: no method `foo` found for struct `crate::S` in the current scope
        ╭─[ main.rs:10:25 ]
        │
     10 │     println!("{}", S(1).foo());
        │                         ─┬─
        │                          ╰─── unresolved name
    ────╯
    "#
    );
}

#[test]
fn associated_const_from_failed_impl() {
    assert_error!(
        r#"
        struct S(u32);

        impl MissingA {
            const LIMIT: u32 = 1;
        }

        fn main() {
            println!("{}", S::LIMIT);
        }
        "#,
        rustc: "no associated function or constant named `LIMIT` found for struct `S` in the current scope",
        @r#"
    Error: cannot find `LIMIT` in `crate::S`
       ╭─[ main.rs:8:23 ]
       │
     8 │     println!("{}", S::LIMIT);
       │                       ──┬──
       │                         ╰──── not found
       │
       ├─[ main.rs:8:23 ]
       │
     3 │ impl MissingA {
       │ ──┬─ ────┬───
       │   ╰──────────── note: this impl failed to parse
       │          │
       │          ╰───── cannot find `MissingA` in current scope
    ───╯
    "#
    );
}

#[test]
fn associated_type_from_failed_impl() {
    assert_error!(
        r#"
        struct S(u32);

        impl MissingA {
            type Item = u32;
        }

        fn main() {
            let x: S::Item = 1;
            println!("{}", x);
        }
        "#,
        rustc: "ambiguous associated type",
        @"
    Error: cannot find `Item` in `crate::S`
            ╭─[ main.rs:8:15 ]
            │
          8 │     let x: S::Item = 1;
            │               ──┬─
            │                 ╰─── not found
            │
            ├─[ core.rs:999:9 ]
            │
            │             type Item = I::Item;
            │                  ──┬─
            │                    ╰─── associated type `Item` from trait `core::async_iter::async_iter::IntoAsyncIterator` is unavailable:
            │                    │
            │                    ╰─── the trait bound `crate::S: core::async_iter::async_iter::AsyncIterator` is not satisfied
            │
            ├─[ core.rs:999:9 ]
            │
            │         impl<I: AsyncIterator> IntoAsyncIterator for I {
            │                 ──────┬──────
            │                       ╰──────── trait bound introduced here
            │             type Item = I::Item;
            │                  ──┬─
            │                    ╰─── trait `core::async_iter::async_iter::AsyncIterator` is not implemented for struct `crate::S`
            │
            │                 type Item = I::Item;
            │                      ──┬─
            │                        ╰─── associated type `Item` from trait `core::iter::traits::collect::IntoIterator` is unavailable:
            │                        │
            │                        ╰─── the trait bound `crate::S: core::iter::traits::iterator::Iterator` is not satisfied
            │
            ├─[ core.rs:999:9 ]
            │
            │             impl<I: [const] Iterator> const IntoIterator for I {
            │                     ────────┬───────
            │                             ╰───────── trait bound introduced here
            │                 type Item = I::Item;
            │                      ──┬─
            │                        ╰─── trait `core::iter::traits::iterator::Iterator` is not implemented for struct `crate::S`
            │
            ├─[ main.rs:8:15 ]
            │
          3 │ impl MissingA {
            │ ──┬─ ────┬───
            │   ╰──────────── note: this impl failed to parse
            │          │
            │          ╰───── cannot find `MissingA` in current scope
    ────────╯
    "
    );
}

/// `core` is both where the impls on a primitive live and where the impls on pointers
/// themselves live, and a pointer's owning package is its target's. A pointer to a
/// primitive used to be looked up in `core` twice, which found the one `is_null` twice and
/// reported the two copies as conflicting candidates.
#[test]
fn method_on_pointer_to_primitive() {
    assert_output(
        r#"
        struct S(i32);

        fn main() {
            let x = 5;
            let p: *const i32 = &x;
            println!("{}", p.is_null());

            let mut y = 7;
            let q: *mut i32 = &mut y;
            println!("{}", q.is_null());

            let s = S(1);
            let ps: *const S = &s;
            println!("{}", ps.is_null());

            let c = core::cell::Cell::new(3);
            let pc: *const core::cell::Cell<i32> = &c;
            println!("{}", pc.is_null());
        }
        "#,
        "
        false
        false
        false
        false
        ",
    );
}

/// A candidate whose `where` clause cannot hold is discarded and the search moves on.
#[test]
fn method_on_mutable_slice_skips_a_candidate_whose_bound_cannot_hold() {
    assert_output(
        r#"
        fn count<T>(s: &mut [T]) -> usize {
            s.len()
        }

        fn main() {
            let mut a = [10u32, 20, 30];
            let s: &mut [u32] = &mut a;
            println!("{}", count(s));
        }
        "#,
        "3",
    );
}

/// A `self` method is reachable through a reference: the probe dereferences the receiver and
/// copies the value out of the place behind it. Only a `Copy` type can be reached that way --
/// anything else would be a move out of a borrow.
#[test]
fn method_taking_self_by_value_called_through_a_reference() {
    assert_output(
        r#"
        struct Point {
            x: u32,
            y: u32,
        }

        impl Clone for Point {
            fn clone(&self) -> Point {
                Point {
                    x: self.x,
                    y: self.y,
                }
            }
        }

        impl Copy for Point {}

        impl Point {
            fn sum(self) -> u32 {
                self.x + self.y
            }
        }

        trait Doubled {
            fn doubled(self) -> u32;
        }

        impl Doubled for u32 {
            fn doubled(self) -> u32 {
                self * 2
            }
        }

        fn main() {
            let point = Point { x: 2, y: 3 };
            let reference = &point;
            println!("{}", reference.sum());
            println!("{}", (&&point).sum());
            println!("{}", (&21u32).doubled());
        }
        "#,
        "
        5
        5
        42
        ",
    );
}
