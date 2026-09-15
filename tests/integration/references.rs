use crate::{assert_error, runner::assert_output};

#[test]
fn double_immutable_reference() {
    assert_output(
        r#"
        fn main() {
            let x = 1;
            let x_ref = &x;
            let x_ref2 = &x;
            println!("{}", x_ref);
            println!("{}", x_ref2);
        }
        "#,
        "
        1
        1",
    );
}

/// A reference is `Copy`, so a binding holding one is not moved out of by a use. `core`
/// says so with `impl<T: ?Sized> Copy for &T`, which is registered under an erased key --
/// finding it at all is what [`TypeKey::lookup_keys`] is for.
#[test]
fn reference_is_copy() {
    assert_output(
        r#"
        fn show(value: &i32) {
            println!("{}", *value);
        }

        fn main() {
            let x = 5;
            let r = &x;
            show(r);
            show(r);
            println!("{}", *r);
        }
        "#,
        "
        5
        5
        5
        ",
    );
}

#[test]
#[ignore]
fn double_mutable_reference() {
    assert_error!(
        r#"
        fn main() {
            let x = 1;
            let x_ref = &mut x;
            let x_ref2 = &mut x;
            println!("{}", x_ref);
            println!("{}", x_ref2);
        }
        "#,
        @"
    Error: cannot borrow value as mutable more than once at a time
       ╭─[ main.rs:4:23 ]
       │
     4 │     let x_ref2 = &mut x;
       │                       ┬
       │                       ╰── second borrow occurs here
    ───╯
    "
    );
}

#[test]
#[ignore]
fn immutable_and_mutable_reference() {
    assert_error!(
        r#"
        fn main() {
            let x = 1;
            let x_ref = &x;
            let x_ref2 = &mut x;
            println!("{}", x_ref);
            println!("{}", x_ref2);
        }
        "#,
        @"
    Error: cannot borrow value as mutable because it is also borrowed as immutable
       ╭─[ main.rs:4:23 ]
       │
     4 │     let x_ref2 = &mut x;
       │                       ┬
       │                       ╰── second borrow occurs here
    ───╯
    "
    );
}

#[test]
#[ignore]
fn mutable_and_immutable_reference() {
    assert_error!(
        r#"
        fn main() {
            let x = 1;
            let x_ref = &mut x;
            let x_ref2 = &x;
            println!("{}", x_ref);
            println!("{}", x_ref2);
        }
        "#,
        @"
    Error: cannot borrow value as immutable because it is also borrowed as mutable
       ╭─[ main.rs:4:19 ]
       │
     4 │     let x_ref2 = &x;
       │                   ┬
       │                   ╰── second borrow occurs here
    ───╯
    "
    );
}

#[test]
#[ignore]
fn double_mutable_reference_in_scopes() {
    assert_output(
        r#"
        fn main() {
            let mut x = 1;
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
        "
        1
        1",
    );
}

#[test]
#[ignore]
fn assign_after_mut_ref() {
    assert_error!(
        r#"
        fn main() {
            let mut x = 1;
            let x_ref = &mut x;
            x = 2;
            x_ref;
        }
        "#,
        @"
    Error: cannot borrow value as mutable more than once at a time
       ╭─[ main.rs:4:5 ]
       │
     4 │     x = 2;
       │     ┬
       │     ╰── second borrow occurs here
    ───╯
    "
    );
}

#[test]
#[ignore]
fn assign_after_ref() {
    assert_error!(
        r#"
        fn main() {
            let mut x = 1;
            let x_ref = &x;
            x = 2;
            x_ref;
        }
        "#,
        @"
    Error: cannot borrow value as mutable because it is also borrowed as immutable
       ╭─[ main.rs:4:5 ]
       │
     4 │     x = 2;
       │     ┬
       │     ╰── second borrow occurs here
    ───╯
    "
    );
}

#[test]
fn double_mutable_reference_in_scopes_with_assign() {
    assert_output(
        r#"
        fn main() {
            let mut x = 1;
            {
                let x_ref = &mut x;
                println!("{}", &x_ref);
                *x_ref = 2;
            }
            {
                let x_ref2 = &mut x;
                println!("{}", x_ref2);
            }
        }
        "#,
        "
        1
        2
        ",
    );
}

#[test]
fn single_deref_assign() {
    assert_output(
        r#"
        fn main() {
            let mut x = 1;
            {
                let mut x_ref = &mut x;
                *x_ref = 2;
            }
            println!("{}", x);
        }
        "#,
        "2",
    );
}

#[test]
fn double_deref_assign() {
    assert_output(
        r#"
        fn main() {
            let mut x = 1;
            {
                let mut x_ref = &mut x;
                let x_ref_ref = &mut x_ref;
                **x_ref_ref = 2;
            }
            println!("{}", x);
        }
        "#,
        "2",
    );
}

#[test]
fn triple_deref_assign() {
    assert_output(
        r#"
        fn main() {
            let mut x = 1;
            {
                let mut x_ref = &mut x;
                let mut x_ref_ref = &mut x_ref;
                let mut x_ref_ref_ref = &mut x_ref_ref;
                ***x_ref_ref_ref = 2;
            }
            println!("{}", x);
        }
        "#,
        "2",
    );
}
