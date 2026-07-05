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
fn function_call() -> anyhow::Result<()> {
    assert_eq!(
        execute(
            r#"
            fn alu(a: u32, b: u32, sel: bool) -> u32 {
                if sel {
                    a + b
                } else {
                    a - b
                }
            }

            fn main() {
                println!("{}", alu(10_u32, 5_u32, true));
                println!("{}", alu(10_u32, 5_u32, false));
            }
            "#,
        ),
        "15\n5\n"
    );
    Ok(())
}

#[test]
fn expected_function() {
    assert_snapshot!(execute_expecting_error(
    r#"
    fn main() {
        let foo = 42_u32;
        println!("{}", foo(10_u32));
    }
    "#),

    @r#"
    Error: expected function, found u32
       ╭─[ main.rs:3:20 ]
       │
     3 │     println!("{}", foo(10_u32));
       │                    ─┬─
       │                     ╰─── not a function
    ───╯
    "#,
    );
}

#[test]
fn incorrect_number_of_function_parameters() {
    assert_snapshot!(execute_expecting_error(
    r#"
    fn foo(a: u32, b: u32) -> u32 {
        a + b
    }

    fn main() {
        println!("{}", foo(10_u32));
    }
    "#),

    @r#"
    Error: invalid number of arguments: expected 2, provided 1
       ╭─[ main.rs:6:20 ]
       │
     6 │     println!("{}", foo(10_u32));
       │                    ─────┬─────
       │                         ╰─────── wrong number of arguments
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
fn incorrect_return_type_from_a_function() {
    assert_snapshot!(execute_expecting_error(
    r#"
    fn foo(a: u32, b: u32) -> u32 {
        true
    }

    fn main() {
        println!("{}", foo(10_u32, 20_u32));
    }
    "#),

    @"
    Error: type mismatch: expected u32, provided bool
       ╭─[ main.rs:2:5 ]
       │
     2 │     true
       │     ──┬─
       │       ╰─── type mismatch
    ───╯
    ",
    );
}

#[test]
fn function_return() -> anyhow::Result<()> {
    assert_eq!(
        execute(
            r#"
            fn x() -> u32 {
                println!("{}", 1_u32);
                return 42_u32;
                println!("{}", 2_u32);
            }

            fn main() {
                println!("{}", x());
            }
            "#,
        ),
        "1\n42\n"
    );
    Ok(())
}

#[test]
fn function_empty_return() -> anyhow::Result<()> {
    assert_eq!(
        execute(
            r#"
            fn x() {
                println!("{}", 1_u32);
                return;
                println!("{}", 2_u32);
            }

            fn main() {
                x();
            }
            "#,
        ),
        "1\n"
    );
    Ok(())
}

#[test]
fn incorrect_empty_early_return_from_a_function() {
    assert_snapshot!(execute_expecting_error(
    r#"
    fn foo(a: u32, b: u32) -> u32 {
        if a == b {
            return;
        }
        1_u32
    }

    fn main() {
        println!("{}", foo(1, 1));
    }
    "#),

    @"
    Error: type mismatch: expected u32, provided ()
       ╭─[ main.rs:3:9 ]
       │
     3 │         return;
       │         ───┬──
       │            ╰──── type mismatch
    ───╯
    ",
    );
}

#[test]
fn incorrect_early_return_type_from_a_function() {
    assert_snapshot!(execute_expecting_error(
    r#"
    fn foo(a: u32, b: u32) -> u32 {
        if a == b {
            return true;
        }
        1_u32
    }

    fn main() {
        println!("{}", foo(1, 1));
    }
    "#),

    @"
    Error: type mismatch: expected u32, provided bool
       ╭─[ main.rs:3:16 ]
       │
     3 │         return true;
       │                ──┬─
       │                  ╰─── type mismatch
    ───╯
    ",
    );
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
