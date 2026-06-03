use {
    crate::runner::{execute, execute_expecting_error},
    insta::assert_snapshot,
};

#[test]
fn double_immutable_reference() {
    let output = execute(
        r#"
fn main() {
    let x = 1_u32;
    let x_ref = &x;
    let x_ref2 = &x;
    println!("{}", x_ref);
    println!("{}", x_ref2);
}
    "#,
    )
    .unwrap();
    assert_eq!(output, "1\n1\n");
}

#[test]
fn double_mutable_reference() {
    let error = execute_expecting_error(
        r#"
fn main() {
    let x = 1_u32;
    let x_ref = &mut x;
    let x_ref2 = &mut x;
    println!("{}", x_ref);
    println!("{}", x_ref2);
}
    "#,
    );
    assert_snapshot!(error, @"
    Error: cannot borrow value as immutable because it is also borrowed as mutable
       ╭─[ main.rs:5:23 ]
       │
     5 │     let x_ref2 = &mut x;
       │                       ┬
       │                       ╰── second borrow occurs here
    ───╯
    ");
}

#[test]
fn immutable_and_mutable_reference() {
    let error = execute_expecting_error(
        r#"
fn main() {
    let x = 1_u32;
    let x_ref = &x;
    let x_ref2 = &mut x;
    println!("{}", x_ref);
    println!("{}", x_ref2);
}
    "#,
    );
    assert_snapshot!(error, @"
    Error: cannot borrow value as immutable because it is also borrowed as mutable
       ╭─[ main.rs:5:23 ]
       │
     5 │     let x_ref2 = &mut x;
       │                       ┬
       │                       ╰── second borrow occurs here
    ───╯
    ");
}

#[test]
fn mutable_and_immutable_reference() {
    let error = execute_expecting_error(
        r#"
fn main() {
    let x = 1_u32;
    let x_ref = &mut x;
    let x_ref2 = &x;
    println!("{}", x_ref);
    println!("{}", x_ref2);
}
    "#,
    );
    assert_snapshot!(error, @"
    Error: cannot borrow value as immutable because it is also borrowed as mutable
       ╭─[ main.rs:5:19 ]
       │
     5 │     let x_ref2 = &x;
       │                   ┬
       │                   ╰── second borrow occurs here
    ───╯
    ");
}

#[test]
fn double_mutable_reference_in_scopes() {
    let output = execute(
        r#"
fn main() {
    let mut x = 1_u32;
    {
        let x_ref = &mut x;
        println!("{}", x_ref);
    }
    {
        let x_ref2 = &mut x;
        println!("{}", x_ref2);
    }
}
    "#,
    )
    .unwrap();
    assert_eq!(output, "1\n1\n");
}
