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

/// A reference coerces to a raw pointer where one is expected -- in an argument, and in a
/// `let` with a type. `core` relies on it for `ptr::metadata(self)`.
#[test]
fn reference_coerces_to_pointer() {
    assert_output(
        r#"
        fn show(p: *const u32) {
            unsafe {
                println!("{}", *p);
            }
        }

        fn main() {
            let x = 5u32;
            show(&x);
            let q: *const u32 = &x;
            unsafe {
                println!("{}", *q);
            }
            let mut y = 7u32;
            let m: *mut u32 = &mut y;
            unsafe {
                *m = 9;
            }
            println!("{}", y);
        }
        "#,
        "
        5
        5
        9
        ",
    );
}

/// A generic `*const T` parameter infers `T` from the pointer it is given, wide or thin.
#[test]
fn pointer_type_is_inferred() {
    assert_output(
        r#"
        fn id<T>(p: *const T) -> *const T {
            p
        }

        fn main() {
            let x = 5u32;
            let q = id(&x);
            unsafe {
                println!("{}", *q);
            }
            let a = [1u32, 2, 3];
            let s = id(&a as &[u32] as *const [u32]);
            unsafe {
                println!("{}", *s);
            }
        }
        "#,
        "
        5
        [1, 2, 3]
        ",
    );
}

/// A shared reference is not a mutable pointer.
#[test]
fn shared_reference_does_not_coerce_to_mut_pointer() {
    assert_error!(
        r#"
        fn main() {
            let x = 5u32;
            let p: *mut u32 = &x;
            println!("{}", 1);
        }
        "#,
        @"
    Error: type mismatch: expected `&u32`, provided `*mut u32`
       ╭─[ main.rs:3:9 ]
       │
     3 │     let p: *mut u32 = &x;
       │         ┬             ─┬
       │         ╰───────────────── type mismatch
       │                        │
       │                        ╰── expected type `&u32` based on this
    ───╯
    "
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
