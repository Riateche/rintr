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

#[test]
fn assign_after_mut_ref() {
    let error = execute_expecting_error(
        r#"
fn main() {
    let mut x = 1_u32;
    let x_ref = &mut x;
    x = 2_u32;
    x_ref;
}
    "#,
    );
    assert_snapshot!(error, @"
    Error: cannot borrow value as immutable because it is also borrowed as mutable
       ╭─[ main.rs:5:5 ]
       │
     5 │     x = 2_u32;
       │     ┬
       │     ╰── second borrow occurs here
    ───╯
    ");
}

#[test]
fn assign_after_ref() {
    let error = execute_expecting_error(
        r#"
fn main() {
    let mut x = 1_u32;
    let x_ref = &x;
    x = 2_u32;
    x_ref;
}
    "#,
    );
    assert_snapshot!(error, @"
    Error: cannot borrow value as immutable because it is also borrowed as mutable
       ╭─[ main.rs:5:5 ]
       │
     5 │     x = 2_u32;
       │     ┬
       │     ╰── second borrow occurs here
    ───╯
    ");
}

#[test]
fn double_mutable_reference_in_scopes_with_assign() {
    let output = execute(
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
    )
    .unwrap();
    assert_eq!(output, "1\n2\n");
}

#[test]
fn single_deref_assign() {
    let output = execute(
        r#"
fn main() {
    let mut x = 1_u32;
    {
        let mut x_ref = &mut x;
        *x_ref = 2_u32;
    }
    println!("{}", x);
}"#,
    )
    .unwrap();
    assert_eq!(output, "2\n");
}

#[test]
fn double_deref_assign() {
    let output = execute(
        r#"
fn main() {
    let mut x = 1_u32;
    {
        let mut x_ref = &mut x;
        let x_ref_ref = &mut x_ref;
        **x_ref_ref = 2_u32;
    }
    println!("{}", x);
}"#,
    )
    .unwrap();
    assert_eq!(output, "2\n");
}

#[test]
fn triple_deref_assign() {
    let output = execute(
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
}"#,
    )
    .unwrap();
    assert_eq!(output, "2\n");
}
