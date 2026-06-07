use {
    crate::runner::{execute, execute_expecting_error},
    insta::assert_snapshot,
};

#[test]
fn double_immutable_reference() {
    assert_eq!(
        execute(
            r#"
            fn main() {
                let x = 1_u32;
                let x_ref = &x;
                let x_ref2 = &x;
                println!("{}", x_ref);
                println!("{}", x_ref2);
            }
            "#,
        ),
        "1\n1\n"
    );
}

#[test]
fn double_mutable_reference() {
    assert_snapshot!(execute_expecting_error(
    r#"
    fn main() {
        let x = 1_u32;
        let x_ref = &mut x;
        let x_ref2 = &mut x;
        println!("{}", x_ref);
        println!("{}", x_ref2);
    }
    "#),

    @"
    Error: cannot borrow value as immutable because it is also borrowed as mutable
       ╭─[ main.rs:4:23 ]
       │
     4 │     let x_ref2 = &mut x;
       │                       ┬
       │                       ╰── second borrow occurs here
    ───╯
    ");
}

#[test]
fn immutable_and_mutable_reference() {
    assert_snapshot!(execute_expecting_error(
    r#"
    fn main() {
        let x = 1_u32;
        let x_ref = &x;
        let x_ref2 = &mut x;
        println!("{}", x_ref);
        println!("{}", x_ref2);
    }
    "#),

    @"
    Error: cannot borrow value as immutable because it is also borrowed as mutable
       ╭─[ main.rs:4:23 ]
       │
     4 │     let x_ref2 = &mut x;
       │                       ┬
       │                       ╰── second borrow occurs here
    ───╯
    ");
}

#[test]
fn mutable_and_immutable_reference() {
    assert_snapshot!(execute_expecting_error(
    r#"
    fn main() {
        let x = 1_u32;
        let x_ref = &mut x;
        let x_ref2 = &x;
        println!("{}", x_ref);
        println!("{}", x_ref2);
    }"#),

    @"
    Error: cannot borrow value as immutable because it is also borrowed as mutable
       ╭─[ main.rs:4:19 ]
       │
     4 │     let x_ref2 = &x;
       │                   ┬
       │                   ╰── second borrow occurs here
    ───╯
    ");
}

#[test]
fn double_mutable_reference_in_scopes() {
    assert_eq!(
        execute(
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
        ),
        "1\n1\n"
    );
}

#[test]
fn assign_after_mut_ref() {
    assert_snapshot!(execute_expecting_error(
    r#"
    fn main() {
        let mut x = 1_u32;
        let x_ref = &mut x;
        x = 2_u32;
        x_ref;
    }
    "#),

    @"
    Error: cannot borrow value as immutable because it is also borrowed as mutable
       ╭─[ main.rs:4:5 ]
       │
     4 │     x = 2_u32;
       │     ┬
       │     ╰── second borrow occurs here
    ───╯
    ");
}

#[test]
fn assign_after_ref() {
    assert_snapshot!(execute_expecting_error(
    r#"
    fn main() {
        let mut x = 1_u32;
        let x_ref = &x;
        x = 2_u32;
        x_ref;
    }
    "#),

    @"
    Error: cannot borrow value as immutable because it is also borrowed as mutable
       ╭─[ main.rs:4:5 ]
       │
     4 │     x = 2_u32;
       │     ┬
       │     ╰── second borrow occurs here
    ───╯
    ");
}

#[test]
fn double_mutable_reference_in_scopes_with_assign() {
    assert_eq!(
        execute(
            r#"
            fn main() {
                let mut x = 1_u32;
                {
                    let x_ref = &mut x;
                    println!("{}", x_ref);
                    *x_ref = 2_u32;
                }
                {
                    let x_ref2 = &mut x;
                    println!("{}", x_ref2);
                }
            }
            "#,
        ),
        "1\n2\n"
    );
}

#[test]
fn single_deref_assign() {
    assert_eq!(
        execute(
            r#"
            fn main() {
                let mut x = 1_u32;
                {
                    let mut x_ref = &mut x;
                    *x_ref = 2_u32;
                }
                println!("{}", x);
            }"#,
        ),
        "2\n"
    );
}

#[test]
fn double_deref_assign() {
    assert_eq!(
        execute(
            r#"
            fn main() {
                let mut x = 1_u32;
                {
                    let mut x_ref = &mut x;
                    let x_ref_ref = &mut x_ref;
                    **x_ref_ref = 2_u32;
                }
                println!("{}", x);
            }
            "#,
        ),
        "2\n"
    );
}

#[test]
fn triple_deref_assign() {
    assert_eq!(
        execute(
            r#"
            fn main() {
                let mut x = 1_u32;
                {
                    let mut x_ref = &mut x;
                    let mut x_ref_ref = &mut x_ref;
                    let mut x_ref_ref_ref = &mut x_ref_ref;
                    ***x_ref_ref_ref = 2_u32;
                }
                println!("{}", x);
            }
            "#,
        ),
        "2\n"
    );
}
