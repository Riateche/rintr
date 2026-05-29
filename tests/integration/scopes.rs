use {
    crate::runner::{execute, execute_expecting_error},
    insta::assert_snapshot,
};

#[test]
fn scopes() -> anyhow::Result<()> {
    let stdout = execute(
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
    )?;
    assert_eq!(stdout, "1\n2\n1\n");
    Ok(())
}

#[test]
fn modules() -> anyhow::Result<()> {
    let stdout = execute(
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
    )?;
    assert_eq!(stdout, "A\nB\n");
    Ok(())
}

#[test]
fn duplicate_module_definitions() {
    let error = execute_expecting_error(
        r#"
mod foo {} // 1

mod foo {} // 2
        "#,
    );
    assert_snapshot!(error, @
        "
    Error: the name `foo` is defined multiple times
       ╭─[ main.rs:4:5 ]
       │
     2 │ mod foo {} // 1
       │     ─┬─
       │      ╰─── previous definition of `foo` here
       │
     4 │ mod foo {} // 2
       │     ─┬─
       │      ╰─── `foo` redefined here
    ───╯
    ",
    );
}

#[test]
fn duplicate_module_and_enum_definitions() {
    let error = execute_expecting_error(
        r#"
mod foo {}
enum foo {}
        "#,
    );
    assert_snapshot!(error, @r#"
    Error: the name `foo` is defined multiple times
       ╭─[ main.rs:3:6 ]
       │
     2 │ mod foo {}
       │     ─┬─
       │      ╰─── previous definition of `foo` here
     3 │ enum foo {}
       │      ─┬─
       │       ╰─── `foo` redefined here
    ───╯
    "#);
}
