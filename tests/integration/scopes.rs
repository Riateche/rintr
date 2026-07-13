use {
    crate::runner::{execute, execute_expecting_error},
    insta::assert_snapshot,
};

#[test]
fn scopes() -> anyhow::Result<()> {
    assert_eq!(
        execute(
            r#"
            fn main() {
                let a = 1_u32;
                println!("{}", a);
                {
                    let a = 2_u32;
                    println!("{}", a);
                }
                println!("{}", a);
            }
            "#,
        ),
        "1\n2\n1\n"
    );
    Ok(())
}

#[test]
fn scope_inaccessible_after_block() {
    assert_snapshot!(execute_expecting_error(
    r#"
    fn main() {
        let a = 1_u32;
        println!("{}", a);
        {
            let b = 2_u32;
            println!("{}", a);
        }
        println!("{}", b);
        println!("{}", a);
    }
    "#),

    @r#"
    Error: cannot find `b` in current scope
       ╭─[ main.rs:8:20 ]
       │
     8 │     println!("{}", b);
       │                    ┬
       │                    ╰── not found
    ───╯
    "#);
}

#[test]
fn value_inaccessible_after_scope() {
    assert_snapshot!(execute_expecting_error(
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
    "#),

    @r#"
    Error: cannot borrow value because it was already dropped
       ╭─[ main.rs:8:25 ]
       │
     8 │     println!("{}", 2.ne(b));
       │                         ┬
       │                         ╰── borrow failed
    ───╯
    "#);
}

#[test]
fn modules() -> anyhow::Result<()> {
    assert_eq!(
        execute(
            r#"
            mod hello {
                pub enum World {
                    A,
                    B,
                }
            }

            fn main() {
                let a = hello::World::A;
                println!("{}", a);

                let b = crate::hello::World::B;
                println!("{}", b);
            }
            "#,
        ),
        "A\nB\n"
    );
    Ok(())
}

#[test]
fn duplicate_module_definitions() {
    assert_snapshot!(execute_expecting_error(
    r#"
    mod foo {} // 1

    mod foo {} // 2
    "#),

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
    ",
    );
}

#[test]
fn duplicate_module_and_enum_definitions() {
    assert_snapshot!(execute_expecting_error(
    r#"
    mod foo {}
    enum foo {}
    "#),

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
    ");
}

#[test]
fn scope_inaccessible_in_const() {
    assert_snapshot!(execute_expecting_error(
    r#"
    const X: u32 = a + 1u32;
    fn main() {
        let a = 1_u32;
        println!("{}", X);
    }
    "#),

    @"
    Error: cannot find `a` in current scope
       ╭─[ main.rs:1:16 ]
       │
     1 │ const X: u32 = a + 1u32;
       │                ┬
       │                ╰── not found
    ───╯
    ");
}
