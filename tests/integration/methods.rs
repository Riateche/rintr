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
        enum A { B }
        impl A {
            fn foo(self, a: u32) -> u32 {
                self + 3 + a
            }
        }

        fn main() {
            println!("{}", A::B.foo());
        }
        "#,
        @r#"
    Error: invalid number of arguments: expected 1, provided 0
       ╭─[ main.rs:9:20 ]
       │
     9 │     println!("{}", A::B.foo());
       │                    ─────┬────
       │                         ╰────── invalid number of arguments
    ───╯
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
            println!("{}", s);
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
