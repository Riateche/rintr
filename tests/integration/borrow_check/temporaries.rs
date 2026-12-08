//! How long temporaries live, and what borrowing one keeps borrowed.

use crate::{assert_error, runner::assert_output};

#[test]
fn temporaries_extended_by_let() {
    assert_output(
        r#"
        struct D(u32);

        impl Drop for D {
            fn drop(&mut self) {
                println!("drop {}", self.0);
            }
        }

        struct Pair<'a> {
            a: &'a D,
            b: u32,
        }

        fn make(n: u32) -> D {
            D(n)
        }

        fn main() {
            let r = &make(1);
            let field = &make(2).0;
            let (x, y) = (&make(3), make(4));
            let pair = Pair { a: &make(5), b: 6 };
            let ref by_ref = make(7);
            let block = { &make(8) };
            make(9);
            println!("{} {} {} {}", r.0, field, x.0, y.0);
            println!("{} {} {} {}", pair.a.0, pair.b, by_ref.0, block.0);
        }
        "#,
        "
        drop 9
        1 2 3 4
        5 6 7 8
        drop 8
        drop 7
        drop 5
        drop 4
        drop 3
        drop 2
        drop 1
        ",
    );
}

/// The forms that pass the extension on to what is inside them: the arguments of a tuple
/// struct or variant, the branches of an `if` and the arms of a `match`, an array that
/// becomes a slice, and what is indexed.

#[test]
fn temporaries_extended_through_constructors_and_branches() {
    assert_output(
        r#"
        struct D(u32);

        impl Drop for D {
            fn drop(&mut self) {
                println!("drop {}", self.0);
            }
        }

        struct Wrapper<'a>(&'a D);

        fn make(n: u32) -> D {
            D(n)
        }

        fn pair(n: u32) -> [D; 2] {
            [D(n), D(n + 1)]
        }

        fn main() {
            let c = true;
            let wrapper = Wrapper(&make(1));
            let some = Some(&make(2));
            let branch = if c { &make(3) } else { &make(4) };
            let arm = match c {
                true => &make(5),
                false => &make(6),
            };
            let slice: &[D] = &[make(7), make(8)];
            let element = &pair(9)[1];
            make(11);
            println!("{} {}", wrapper.0.0, some.unwrap().0);
            println!("{} {} {} {}", branch.0, arm.0, slice.len(), element.0);
        }
        "#,
        "
        drop 11
        1 2
        3 5 2 10
        drop 9
        drop 10
        drop 7
        drop 8
        drop 5
        drop 3
        drop 2
        drop 1
        ",
    );
}

#[test]
fn temporaries_behind_dereferences_are_extended() {
    assert_output(
        r#"
        extern crate alloc;

        use {
            alloc::{boxed::Box, string::String},
            core::ops::{Deref, DerefMut},
        };

        struct D(u32);

        impl Drop for D {
            fn drop(&mut self) {
                println!("drop {}", self.0);
            }
        }

        struct Holder {
            inner: D,
        }

        impl Deref for Holder {
            type Target = D;

            fn deref(&self) -> &D {
                &self.inner
            }
        }

        impl DerefMut for Holder {
            fn deref_mut(&mut self) -> &mut D {
                &mut self.inner
            }
        }

        fn hold(n: u32) -> Holder {
            Holder { inner: D(n) }
        }

        fn main() {
            let explicit = &*hold(1);
            let coerced: &D = &hold(2);
            let field = &hold(3).0;
            let written = &mut *hold(4);
            written.0 += 10;
            let boxed = &Box::new(hold(5)).inner;
            let text: &str = &String::from("text");
            let part = &String::from("whole")[1..];
            hold(6);
            println!("{} {} {}", explicit.0, coerced.0, field);
            println!("{} {} {} {}", written.0, boxed.0, text, part);
        }
        "#,
        "
        drop 6
        1 2 3
        14 5 text hole
        drop 5
        drop 14
        drop 3
        drop 2
        drop 1
        ",
    );
}

#[test]
fn written_call_of_deref_does_not_extend_its_receiver() {
    assert_error!(
        r#"
        use core::ops::Deref;

        struct Holder {
            inner: u32,
        }

        impl Deref for Holder {
            type Target = u32;

            fn deref(&self) -> &u32 {
                &self.inner
            }
        }

        fn hold(inner: u32) -> Holder {
            Holder { inner }
        }

        fn main() {
            let value = &*hold(1).deref();
            println!("{}", value);
        }
        "#,
        @r#"
    Error: temporary value dropped while borrowed
        ╭─[ main.rs:20:19 ]
        │
     20 │     let value = &*hold(1).deref();
        │     ───────────────┬─┬────────────
        │                    │ ╰────────────── creates a temporary value which is freed while still in use
        │                    │
        │                    ╰──────────────── temporary value is freed at the end of this statement
     21 │     println!("{}", value);
        │     ───┬───
        │        ╰───── borrow later used here
    ────╯
    "#
    );
}

#[test]
fn reference_to_a_constant_with_interior_mutability_is_not_promoted() {
    assert_error!(
        r#"
        use core::cell::Cell;

        const COUNTER: Cell<u32> = Cell::new(0);

        fn counter<'a>() -> &'a Cell<u32> {
            &COUNTER
        }

        fn main() {
            counter().set(1);
        }
        "#,
        @"
    Error: cannot return reference to temporary value
       ╭─[ main.rs:6:5 ]
       │
     6 │     &COUNTER
       │     ────┬───
       │         ╰───── returns a reference to data owned by the current function
    ───╯
    "
    );
}
