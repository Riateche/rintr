//! How a type uses its lifetimes: where a longer one can stand for a shorter one, and
//! where it cannot.

use crate::{assert_error, runner::assert_output};

#[test]
fn cell_takes_only_the_lifetime_it_holds() {
    assert_error!(
        r#"
        use core::cell::Cell;

        fn store<'a>(cell: &Cell<&'a u32>, value: &'a u32) {
            cell.set(value);
        }

        fn main() {
            let outer = 1;
            let cell = Cell::new(&outer);
            {
                let inner = 2;
                store(&cell, &inner);
            }
            println!("{}", cell.get());
        }
        "#,
        @r#"
    Error: `inner` does not live long enough
        ╭─[ main.rs:12:22 ]
        │
     12 │         store(&cell, &inner);
        │                      ───┬──
        │                         ╰──── borrowed value does not live long enough
     13 │     }
        │     ┬
        │     ╰── `inner` dropped here while still borrowed
     14 │     println!("{}", cell.get());
        │                    ──┬─
        │                      ╰─── borrow later used here
    ────╯
    "#
    );
}

#[test]
fn local_borrowed_into_a_mutable_static() {
    assert_error!(
        r#"
        static mut KEPT: &u32 = &0;

        fn main() {
            let x = 1;
            unsafe {
                KEPT = &x;
                println!("{}", *KEPT);
            }
        }
        "#,
        @"
    Error: `x` does not live long enough
       ╭─[ main.rs:6:16 ]
       │
     6 │         KEPT = &x;
       │                ─┬
       │                 ╰── borrowed value does not live long enough
       │
     9 │ }
       │ ┬
       │ ╰── `x` dropped here while still borrowed
    ───╯
    "
    );
}

#[test]
fn function_argument_type_used_for_a_shorter_lifetime() {
    assert_error!(
        r#"
        struct Sink<T>(fn(T));

        fn widen<'a>(sink: Sink<&'static u32>, _other: &'a u32) -> Sink<&'a u32> {
            sink
        }

        fn show(value: &'static u32) {
            println!("{}", value);
        }

        fn main() {
            let one = 1;
            let _ = widen(Sink(show), &one);
        }
        "#,
        @"
    Error: lifetime may not live long enough
       ╭─[ main.rs:4:5 ]
       │
     4 │     sink
       │     ──┬─
       │       ╰─── this requires that `'a` must outlive `'static`
    ───╯
    "
    );
}

#[test]
fn type_behind_a_mutable_pointer_used_for_a_shorter_lifetime() {
    assert_error!(
        r#"
        struct Slot<T>(*mut T);

        fn shorter<'a>(slot: Slot<&'static u32>, _other: &'a u32) -> Slot<&'a u32> {
            slot
        }

        fn main() {
            let one = 1;
            let _ = shorter(Slot(core::ptr::null_mut()), &one);
        }
        "#,
        @"
    Error: lifetime may not live long enough
       ╭─[ main.rs:4:5 ]
       │
     4 │     slot
       │     ──┬─
       │       ╰─── this requires that `'a` must outlive `'static`
    ───╯
    "
    );
}

#[test]
fn variances_that_let_a_value_through() {
    assert_output(
        r#"
        extern crate alloc;

        use {
            alloc::boxed::Box,
            core::{cell::Cell, marker::PhantomData},
        };

        struct Wrapper<T>(T);

        struct Sink<T>(fn(T));

        struct List<'a, T> {
            value: &'a T,
            next: Option<Box<List<'a, T>>>,
        }

        struct Tagged<'a, T> {
            count: u32,
            marker: PhantomData<&'a T>,
        }

        static NAMES: [&str; 2] = ["one", "two"];
        static TWO: u32 = 2;

        fn shorter<'a>(wrapper: Wrapper<&'static u32>, _other: &'a u32) -> Wrapper<&'a u32> {
            wrapper
        }

        fn narrow<'a>(sink: Sink<&'a u32>) -> Sink<&'static u32> {
            sink
        }

        fn list<'a, 'b: 'a>(list: List<'b, u32>, _other: &'a u32) -> List<'a, u32> {
            list
        }

        fn tagged<'a>(tagged: Tagged<'static, u32>, _other: &'a u32) -> Tagged<'a, u32> {
            tagged
        }

        fn name() -> &'static str {
            NAMES[1]
        }

        fn show(value: &u32) {
            println!("{}", value);
        }

        fn main() {
            let one = 1;
            println!("{}", shorter(Wrapper(&TWO), &one).0);
            let sink = narrow(Sink(show));
            (sink.0)(&TWO);
            let list = list(
                List {
                    value: &TWO,
                    next: None,
                },
                &one,
            );
            println!("{} {}", list.value, list.next.is_none());
            let tagged = tagged(
                Tagged {
                    count: 3,
                    marker: PhantomData,
                },
                &one,
            );
            println!("{}", tagged.count);
            println!("{}", name());
            let pointer = &one as *const u32;
            println!("{}", unsafe { *pointer });
            let cell = Cell::new(&one);
            cell.set(&TWO);
            println!("{}", cell.get());
        }
        "#,
        "
        2
        2
        2 true
        3
        two
        1
        2
        ",
    );
}
