//! Function pointers: what calling through one keeps borrowed, and which functions one
//! can point to.

use crate::assert_error;

#[test]
fn result_of_a_function_pointer_keeps_the_argument_borrowed() {
    assert_error!(
        r#"
        fn same(x: &u32) -> &u32 {
            x
        }

        fn main() {
            let f: fn(&u32) -> &u32 = same;
            let r;
            {
                let local = 1;
                r = f(&local);
            }
            println!("{r}");
        }
        "#,
        @r#"
    Error: `local` does not live long enough
        ╭─[ main.rs:10:15 ]
        │
     10 │         r = f(&local);
        │               ───┬──
        │                  ╰──── borrowed value does not live long enough
     11 │     }
        │     ┬
        │     ╰── `local` dropped here while still borrowed
     12 │     println!("{r}");
        │     ───┬───
        │        ╰───── borrow later used here
    ────╯
    "#
    );
}

#[test]
fn function_pointer_that_takes_a_named_lifetime_called_with_a_local() {
    assert_error!(
        r#"
        fn show(x: &u32) {
            println!("{x}");
        }

        fn call<'a>(f: fn(&'a u32), _x: &'a u32) {
            let local = 1;
            f(&local);
        }

        fn main() {
            call(show, &2);
        }
        "#,
        @"
    Error: `local` does not live long enough
       ╭─[ main.rs:7:7 ]
       │
     7 │     f(&local);
       │       ───┬──
       │          ╰──── borrowed value does not live long enough
     8 │ }
       │ ┬
       │ ╰── `local` dropped here while still borrowed
    ───╯
    "
    );
}

#[test]
fn function_that_needs_static_called_through_a_pointer() {
    assert_error!(
        r#"
        fn keep(x: &'static u32) -> u32 {
            *x
        }

        fn main() {
            let f = keep;
            let local = 1;
            println!("{}", f(&local));
        }
        "#,
        @r#"
    Error: `local` does not live long enough
       ╭─[ main.rs:8:22 ]
       │
     8 │     println!("{}", f(&local));
       │                      ───┬──
       │                         ╰──── borrowed value does not live long enough
     9 │ }
       │ ┬
       │ ╰── `local` dropped here while still borrowed
    ───╯
    "#
    );
}

#[test]
fn function_that_needs_static_used_as_a_general_function_pointer() {
    assert_error!(
        r#"
        fn keep(x: &'static u32) -> u32 {
            *x
        }

        fn call(f: fn(&u32) -> u32) -> u32 {
            let local = 1;
            f(&local)
        }

        fn main() {
            println!("{}", call(keep));
        }
        "#,
        @r#"
    Error: mismatched types
        ╭─[ main.rs:11:5 ]
        │
     11 │     println!("{}", call(keep));
        │     ───┬───
        │        ╰───── one type is more general than the other
    ────╯
    "#
    );
}

#[test]
fn function_pointer_in_a_field_that_cannot_hold_a_function_that_needs_static() {
    assert_error!(
        r#"
        struct Table {
            show: fn(&u32) -> u32,
        }

        fn keep(x: &'static u32) -> u32 {
            *x
        }

        fn main() {
            let table = Table { show: keep };
            let local = 1;
            println!("{}", (table.show)(&local));
        }
        "#,
        @"
    Error: mismatched types
        ╭─[ main.rs:10:17 ]
        │
     10 │     let table = Table { show: keep };
        │                 ──────────┬─────────
        │                           ╰─────────── one type is more general than the other
    ────╯
    "
    );
}

#[test]
fn function_pointer_with_linked_lifetimes_keeps_the_argument_borrowed() {
    assert_error!(
        r#"
        extern crate alloc;

        use alloc::vec::Vec;

        fn add<'a>(values: &mut Vec<&'a u32>, value: &'a u32) {
            values.push(value);
        }

        fn main() {
            let mut values = Vec::new();
            let f = add;
            {
                let local = 1;
                f(&mut values, &local);
            }
            println!("{}", values.len());
        }
        "#,
        @r#"
    Error: `local` does not live long enough
        ╭─[ main.rs:14:24 ]
        │
     14 │         f(&mut values, &local);
        │                        ───┬──
        │                           ╰──── borrowed value does not live long enough
     15 │     }
        │     ┬
        │     ╰── `local` dropped here while still borrowed
     16 │     println!("{}", values.len());
        │                    ───┬──
        │                       ╰──── borrow later used here
    ────╯
    "#
    );
}

#[test]
fn result_of_a_function_parameter_keeps_the_argument_borrowed() {
    assert_error!(
        r#"
        fn apply<F: Fn(&u32) -> &u32>(f: F) -> u32 {
            let r;
            {
                let local = 1;
                r = f(&local);
            }
            *r
        }

        fn main() {
            println!("{}", apply(|x| x));
        }
        "#,
        @"
    Error: `local` does not live long enough
       ╭─[ main.rs:5:15 ]
       │
     5 │         r = f(&local);
       │               ───┬──
       │                  ╰──── borrowed value does not live long enough
     6 │     }
       │     ┬
       │     ╰── `local` dropped here while still borrowed
     7 │     *r
       │     ─┬
       │      ╰── borrow later used here
    ───╯
    "
    );
}
