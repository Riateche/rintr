use crate::{assert_error, runner::assert_output};

#[test]
fn scopes() {
    assert_output(
        r#"
        fn main() {
            let a = 1;
            println!("{}", a);
            {
                let a = 2;
                println!("{}", a);
            }
            println!("{}", a);
        }
        "#,
        "
        1
        2
        1
        ",
    );
}

#[test]
fn scope_inaccessible_after_block() {
    assert_error!(
        r#"
        fn main() {
            let a = 1;
            println!("{}", a);
            {
                let b = 2;
                println!("{}", a);
            }
            println!("{}", b);
            println!("{}", a);
        }
        "#,
        rustc: "cannot find value `b` in this scope",
        @r#"
    Error: cannot find `b` in current scope
       ╭─[ main.rs:8:20 ]
       │
     8 │     println!("{}", b);
       │                    ┬
       │                    ╰── not found
    ───╯
    "#
    );
}

#[test]
fn value_inaccessible_after_scope() {
    assert_error!(
        r#"
        fn main() {
            let a = 2;
            let mut b = &a;
            {
                let c = 3;
                b = &c;
            }
            println!("{}", 2.ne(b));
        }
        "#,
        rustc: "`c` does not live long enough",
        @r#"
    Error: `c` does not live long enough
       ╭─[ main.rs:6:13 ]
       │
     6 │         b = &c;
       │             ─┬
       │              ╰── borrowed value does not live long enough
     7 │     }
       │     ┬
       │     ╰── `c` dropped here while still borrowed
     8 │     println!("{}", 2.ne(b));
       │                         ┬
       │                         ╰── borrow later used here
    ───╯
    "#
    );
}

#[test]
fn modules() {
    assert_output(
        r#"
        mod hello {
            #[derive(Debug)]
            pub enum World {
                A,
                B,
            }
        }

        fn main() {
            let a = hello::World::A;
            println!("{:?}", a);

            let b = crate::hello::World::B;
            println!("{:?}", b);
        }
        "#,
        "
        A
        B
        ",
    );
}

#[test]
fn duplicate_function_definitions() {
    assert_error!(
        r#"
        fn a() {}
        fn a() {}
        fn main() {}
        "#,
        @"
    Error: the name `a` is defined multiple times
       ╭─[ main.rs:2:4 ]
       │
     1 │ fn a() {}
       │    ┬
       │    ╰── previous definition of `a` here
     2 │ fn a() {}
       │    ┬
       │    ╰── `a` redefined here
    ───╯
    "
    );
}

#[test]
fn duplicate_module_definitions() {
    assert_error!(
        r#"
        mod foo {} // 1

        mod foo {} // 2
        "#,
        @"
    Error: the name `foo` is defined multiple times
       ╭─[ main.rs:3:5 ]
       │
     1 │ mod foo {} // 1
       │     ─┬─
       │      ╰─── previous definition of `foo` here
       │
     3 │ mod foo {} // 2
       │     ─┬─
       │      ╰─── `foo` redefined here
    ───╯
    "
    );
}

#[test]
fn duplicate_module_and_enum_definitions() {
    assert_error!(
        r#"
        mod foo {}
        enum foo {}
        "#,
        @"
    Error: the name `foo` is defined multiple times
       ╭─[ main.rs:2:6 ]
       │
     1 │ mod foo {}
       │     ─┬─
       │      ╰─── previous definition of `foo` here
     2 │ enum foo {}
       │      ─┬─
       │       ╰─── `foo` redefined here
    ───╯
    "
    );
}

#[test]
fn scope_inaccessible_in_const() {
    assert_error!(
        r#"
        const X: u32 = a + 1u32;
        fn main() {
            let a = 1;
            println!("{}", X);
        }
        "#,
        rustc: "cannot find value `a` in this scope",
        @"
    Error: cannot find `a` in current scope
       ╭─[ main.rs:1:16 ]
       │
     1 │ const X: u32 = a + 1u32;
       │                ┬
       │                ╰── not found
    ───╯
    "
    );
}

/// The bindings a `let` introduces are not in scope in its own initializer, so the
/// initializer of a shadowing `let` reads the binding it shadows.
#[test]
fn shadowing_let_initializer_reads_previous_binding() {
    assert_output(
        r#"
        fn main() {
            let a = 1;
            let a = a + 1;
            let a: u64 = a as u64 + 1;
            println!("{}", a);

            let (b, c) = (1, 2);
            let (b, c) = (c, b);
            println!("{}", b);
            println!("{}", c);

            let d = 5;
            let d = { d * 2 };
            println!("{}", d);
        }
        "#,
        "
        3
        2
        1
        10
        ",
    );
}

/// `let ... else` binds nothing in the scrutinee either, nor in the `else` block.
#[test]
fn shadowing_let_else_scrutinee_reads_previous_binding() {
    assert_output(
        r#"
        fn main() {
            let v = Some(7);
            let Some(v) = v else {
                println!("{}", 0);
                return;
            };
            println!("{}", v);
        }
        "#,
        "7",
    );
}

/// Macro arguments are ordinary expressions, so a construct inside one opens a scope just as
/// it would anywhere else.
#[test]
fn scopes_inside_macro_arguments() {
    assert_output(
        r#"
        fn main() {
            println!("{}", if true { 1 } else { 2 });
            println!("{}", {
                let a = 3;
                a
            });
            assert!(match 4 {
                4 => true,
                _ => false,
            });
            assert_eq!(
                {
                    let b = 5;
                    b
                },
                5
            );
            println!("{}", 6);
        }
        "#,
        "
        1
        3
        6
        ",
    );
}

/// A `const` introduces no scope of its own: its initializer is analysed as a separate body
/// rooted in the enclosing scope. Two of them side by side therefore put their blocks in the
/// same scope, as does a `const` declared among a function body's own blocks.
#[test]
fn const_initializers_share_the_enclosing_scope() {
    assert_output(
        r#"
        const A: u32 = { 1 };
        const B: u32 = {
            let two = 2;
            two
        };

        fn main() {
            let first = { 10 };
            const C: u32 = { 3 };
            let second = { 20 };
            println!("{}", A + B + C + first + second);
        }
        "#,
        "36",
    );
}
