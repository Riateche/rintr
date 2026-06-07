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
