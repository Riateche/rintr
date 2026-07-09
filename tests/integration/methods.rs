use {
    crate::runner::{execute, execute_expecting_error},
    insta::assert_snapshot,
};

#[test]
fn normal_method_call() -> anyhow::Result<()> {
    assert_eq!(
        execute(
            r#"
            struct S;
            impl S {
                fn foo(self, a: u32) -> u32 {
                    a + 3_u32
                }
            }

            fn main() {
                println!("{}", S.foo(2_u32));
            }
            "#,
        ),
        "5\n"
    );
    Ok(())
}

#[test]
fn fully_qualified_method_with_self() -> anyhow::Result<()> {
    assert_eq!(
        execute(
            r#"
            struct S(u32);
            impl S {
                fn foo(self, a: u32) -> u32 {
                    self.0 + a
                }
            }

            fn main() {
                println!("{}", S::foo(S(1), 2_u32));
            }
            "#,
        ),
        "3\n"
    );
    Ok(())
}

#[test]
fn method_call_without_receiver() {
    assert_snapshot!(execute_expecting_error(
    r#"
    struct S(u32);
    impl S {
        fn foo(a: u32) -> u32 {
            3_u32 + a
        }
    }

    fn main() {
        println!("{}", S(1_u32).foo(2_u32));
    }
    "#),

    @r#"
    Error: no method `foo` found for struct `crate::S` in the current scope
       ╭─[ main.rs:9:29 ]
       │
     9 │     println!("{}", S(1_u32).foo(2_u32));
       │                             ─┬─
       │                              ╰─── unresolved name
       │
       ├─[ main.rs:9:29 ]
       │
     3 │     fn foo(a: u32) -> u32 {
       │        ─┬─
       │         ╰─── this is an associated function, not a method
    ───╯
    "#);
}

#[test]
fn not_enough_arguments() {
    assert_snapshot!(execute_expecting_error(
    r#"
    enum A { B }
    impl A {
        fn foo(self, a: u32) -> u32 {
            self + 3_u32 + a
        }
    }

    fn main() {
        println!("{}", A::B.foo());
    }
    "#),

    @r#"
    Error: invalid number of arguments: expected 1, provided 0
       ╭─[ main.rs:9:20 ]
       │
     9 │     println!("{}", A::B.foo());
       │                    ─────┬────
       │                         ╰────── invalid number of arguments
    ───╯
    "#);
}

#[test]
fn fully_qualified_method_with_self_missing_arg() {
    assert_snapshot!(execute_expecting_error(
    r#"
    struct S(u32);
    impl S {
        fn foo(self, a: u32) -> u32 {
            self.0 + a
        }
    }

    fn main() {
        println!("{}", S::foo(2_u32));
    }
    "#),
    @r#"
    Error: invalid number of arguments: expected 2, provided 1
       ╭─[ main.rs:9:20 ]
       │
     9 │     println!("{}", S::foo(2_u32));
       │                    ──────┬──────
       │                          ╰──────── wrong number of arguments
    ───╯
    "#);
}

#[test]
fn missing_method() {
    assert_snapshot!(execute_expecting_error(
    r#"
    enum X {
        A,
    }

    fn main() {
        let x = X::A;
        x.func();
    }
    "#),

    @"
    Error: no method `func` found for enum `crate::X` in the current scope
       ╭─[ main.rs:7:7 ]
       │
     7 │     x.func();
       │       ──┬─
       │         ╰─── unresolved name
    ───╯
    ");
}

#[test]
fn method_without_self() {
    assert_snapshot!(execute_expecting_error(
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
    "#),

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
        │          ╰─── this is an associated function, not a method
    ────╯
    ");
}

#[test]
fn associated_function() -> anyhow::Result<()> {
    assert_eq!(
        execute(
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
        ),
        "S { value: 1 }\n"
    );
    Ok(())
}
