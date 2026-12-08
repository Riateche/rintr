//! Values with drop code, which use what they borrow when they are dropped, and `Box`.

use crate::{assert_error, runner::assert_output};

#[test]
fn drop_code_uses_the_borrow_at_the_end_of_the_scope() {
    assert_error!(
        r#"
        struct Guard<'a>(&'a mut u32);

        impl Drop for Guard<'_> {
            fn drop(&mut self) {
                *self.0 += 1;
            }
        }

        fn main() {
            let mut x = 1;
            let _guard = Guard(&mut x);
            x = 2;
        }
        "#,
        @"
    Error: cannot assign to `x` because it is borrowed
        ╭─[ main.rs:12:5 ]
        │
     12 │     x = 2;
        │     ──┬──
        │       ╰──── `x` is assigned to here but it was already borrowed
        │
        ├─[ main.rs:12:5 ]
        │
     11 │     let _guard = Guard(&mut x);
        │                        ───┬──
        │                           ╰──── `x` is borrowed here
        │
     13 │ }
        │ ┬
        │ ╰── borrow might be used here, when `_guard` is dropped and runs the `Drop` code for type `Guard`
    ────╯
    "
    );
}

#[test]
fn value_with_drop_code_outlives_what_it_borrows() {
    assert_error!(
        r#"
        struct Guard<'a>(&'a u32);

        impl Drop for Guard<'_> {
            fn drop(&mut self) {
                println!("{}", self.0);
            }
        }

        fn main() {
            let _guard;
            let x = 1;
            _guard = Guard(&x);
        }
        "#,
        @"
    Error: `x` does not live long enough
        ╭─[ main.rs:12:20 ]
        │
     12 │     _guard = Guard(&x);
        │                    ─┬
        │                     ╰── borrowed value does not live long enough
     13 │ }
        │ ┬
        │ ╰── `x` dropped here while still borrowed
        │ │
        │ ╰── borrow might be used here, when `_guard` is dropped and runs the `Drop` code for type `Guard`
    ────╯
    "
    );
}

#[test]
fn value_with_drop_code_that_is_gone_borrows_nothing() {
    assert_output(
        r#"
        struct Guard<'a>(&'a mut u32);

        impl Drop for Guard<'_> {
            fn drop(&mut self) {
                *self.0 += 1;
            }
        }

        struct Plain<'a>(&'a mut u32);

        fn main() {
            let mut x = 1;
            let guard = Guard(&mut x);
            drop(guard);
            x += 10;
            {
                let _guard = Guard(&mut x);
            }
            x += 100;
            let _plain = Plain(&mut x);
            x += 1000;
            {
                let guard = Guard(&mut x);
                let moved = guard;
                *moved.0 += 10000;
            }
            println!("{}", x);
        }
        "#,
        "11114",
    );
}

#[test]
fn box_content_borrowed_past_the_box() {
    assert_error!(
        r#"
        extern crate alloc;

        use alloc::boxed::Box;

        fn main() {
            let r;
            {
                let b = Box::new(1);
                r = &*b;
            }
            println!("{}", r);
        }
        "#,
        @r#"
    Error: `*b` does not live long enough
        ╭─[ main.rs:9:13 ]
        │
      9 │         r = &*b;
        │             ─┬─
        │              ╰─── borrowed value does not live long enough
     10 │     }
        │     ┬
        │     ╰── `b` dropped here while still borrowed
     11 │     println!("{}", r);
        │     ───┬───
        │        ╰───── borrow later used here
    ────╯
    "#
    );
}

#[test]
fn box_reassigned_while_its_content_is_borrowed() {
    assert_error!(
        r#"
        extern crate alloc;

        use alloc::boxed::Box;

        fn main() {
            let mut b = Box::new(1);
            let r = &*b;
            b = Box::new(2);
            println!("{} {}", r, b);
        }
        "#,
        @r#"
    Error: cannot assign to `b` because it is borrowed
       ╭─[ main.rs:8:5 ]
       │
     8 │     b = Box::new(2);
       │     ───────┬───────
       │            ╰───────── `b` is assigned to here but it was already borrowed
       │
       ├─[ main.rs:8:5 ]
       │
     7 │     let r = &*b;
       │             ─┬─
       │              ╰─── `*b` is borrowed here
       │
     9 │     println!("{} {}", r, b);
       │     ───┬───
       │        ╰───── borrow later used here
    ───╯
    "#
    );
}

#[test]
fn box_content_borrowed_until_the_box_is_gone() {
    assert_output(
        r#"
        extern crate alloc;

        use alloc::boxed::Box;

        fn main() {
            let mut b = Box::new(1);
            let r = &*b;
            println!("{}", r);
            b = Box::new(2);
            let m = &mut *b;
            *m += 1;
            println!("{}", b);
        }
        "#,
        "1\n3",
    );
}

#[test]
fn value_with_drop_code_inside_a_tuple_outlives_what_it_borrows() {
    assert_error!(
        r#"
        struct Guard<'a>(&'a u32);

        impl Drop for Guard<'_> {
            fn drop(&mut self) {
                println!("{}", self.0);
            }
        }

        fn main() {
            let _pair;
            let x = 1;
            _pair = (Guard(&x), 2);
        }
        "#,
        @"
    Error: `x` does not live long enough
        ╭─[ main.rs:12:20 ]
        │
     12 │     _pair = (Guard(&x), 2);
        │                    ─┬
        │                     ╰── borrowed value does not live long enough
     13 │ }
        │ ┬
        │ ╰── `x` dropped here while still borrowed
        │ │
        │ ╰── borrow might be used here, when `_pair` is dropped and runs the `Drop` code for type `(crate::Guard, i32)`
    ────╯
    "
    );
}

#[test]
fn value_with_drop_code_inside_a_vec_outlives_what_it_borrows() {
    assert_error!(
        r#"
        extern crate alloc;

        use alloc::vec::Vec;

        struct Guard<'a>(&'a u32);

        impl Drop for Guard<'_> {
            fn drop(&mut self) {
                println!("{}", self.0);
            }
        }

        fn main() {
            let mut guards = Vec::new();
            let x = 1;
            guards.push(Guard(&x));
        }
        "#,
        @"
    Error: `x` does not live long enough
        ╭─[ main.rs:16:23 ]
        │
     16 │     guards.push(Guard(&x));
        │                       ─┬
        │                        ╰── borrowed value does not live long enough
     17 │ }
        │ ┬
        │ ╰── `x` dropped here while still borrowed
        │ │
        │ ╰── borrow might be used here, when `guards` is dropped and runs the `Drop` code for type `Vec`
    ────╯
    "
    );
}

#[test]
fn vec_of_references_may_outlive_what_they_borrow() {
    assert_output(
        r#"
        extern crate alloc;

        use alloc::vec::Vec;

        fn main() {
            let mut v = Vec::new();
            let x = 1;
            v.push(&x);
            println!("{}", v[0]);
        }
        "#,
        "1",
    );
}

#[test]
fn assignment_drops_a_value_that_outlived_what_it_borrows() {
    assert_error!(
        r#"
        struct Guard<'a>(&'a u32);

        impl Drop for Guard<'_> {
            fn drop(&mut self) {
                println!("{}", self.0);
            }
        }

        fn main() {
            let y = 2;
            let mut guard = Guard(&y);
            {
                let x = 1;
                guard = Guard(&x);
            }
            guard = Guard(&y);
        }
        "#,
        @"
    Error: `x` does not live long enough
        ╭─[ main.rs:14:23 ]
        │
     14 │         guard = Guard(&x);
        │                       ─┬
        │                        ╰── borrowed value does not live long enough
     15 │     }
        │     ┬
        │     ╰── `x` dropped here while still borrowed
     16 │     guard = Guard(&y);
        │     ────────┬────────
        │             ╰────────── borrow might be used here, when `guard` is dropped and runs the `Drop` code for type `Guard`
    ────╯
    "
    );
}

#[test]
fn value_with_drop_code_reassigned_in_a_loop() {
    assert_output(
        r#"
        struct Guard<'a>(&'a mut u32);

        impl Drop for Guard<'_> {
            fn drop(&mut self) {
                *self.0 += 1;
            }
        }

        fn main() {
            let mut x = 0;
            for _ in 0..3 {
                let guard = Guard(&mut x);
                *guard.0 += 10;
            }
            let mut y = 0;
            let mut guard = Guard(&mut y);
            guard = Guard(&mut x);
            drop(guard);
            println!("{} {}", x, y);
        }
        "#,
        "34 1",
    );
}

#[test]
fn reborrow_through_a_value_with_drop_code_outlives_it() {
    assert_error!(
        r#"
        struct Guard<'a>(&'a mut u32);

        impl Drop for Guard<'_> {
            fn drop(&mut self) {
                *self.0 += 1;
            }
        }

        fn main() {
            let mut x = 0;
            let r;
            {
                let guard = Guard(&mut x);
                r = &mut *guard.0;
            }
            *r = 5;
        }
        "#,
        @"
    Error: borrow may still be in use when destructor runs
        ╭─[ main.rs:14:13 ]
        │
     14 │         r = &mut *guard.0;
        │             ──────┬──────
        │                   ╰──────── borrowed here
     15 │     }
        │     ┬
        │     ╰── here, drop of `guard` needs exclusive access to `*guard.0`, because its type implements the `Drop` trait
     16 │     *r = 5;
        │     ───┬──
        │        ╰──── borrow later used here
    ────╯
    "
    );
}

#[test]
fn reborrow_through_a_value_without_drop_code_outlives_it() {
    assert_output(
        r#"
        struct Plain<'a>(&'a mut u32);

        fn main() {
            let mut x = 0;
            let r;
            {
                let plain = Plain(&mut x);
                r = &mut *plain.0;
            }
            *r = 5;
            println!("{}", x);
        }
        "#,
        "5",
    );
}

#[test]
fn may_dangle_parameter_can_be_dropped_before_the_value() {
    assert_output(
        r#"
        #![feature(dropck_eyepatch)]

        struct Holder<'a, T> {
            first: &'a u32,
            second: T,
        }

        unsafe impl<#[may_dangle] T> Drop for Holder<'_, T> {
            fn drop(&mut self) {
                println!("dropped {}", self.first);
            }
        }

        fn main() {
            let first = 1;
            let holder;
            let second = 2;
            holder = Holder {
                first: &first,
                second: &second,
            };
            println!("{}", holder.second);
        }
        "#,
        "
        2
        dropped 1
        ",
    );
}

#[test]
fn parameter_that_is_not_may_dangle_has_to_outlive_the_value() {
    assert_error!(
        r#"
        #![feature(dropck_eyepatch)]

        struct Holder<'a, T> {
            first: &'a u32,
            second: T,
        }

        unsafe impl<#[may_dangle] T> Drop for Holder<'_, T> {
            fn drop(&mut self) {
                println!("dropped {}", self.first);
            }
        }

        fn main() {
            let second = 2;
            let holder;
            let first = 1;
            holder = Holder {
                first: &first,
                second: &second,
            };
            println!("{}", holder.second);
        }
        "#,
        @"
    Error: `first` does not live long enough
        ╭─[ main.rs:19:16 ]
        │
     19 │         first: &first,
        │                ───┬──
        │                   ╰──── borrowed value does not live long enough
        │
     23 │ }
        │ ┬
        │ ╰── `first` dropped here while still borrowed
        │ │
        │ ╰── borrow might be used here, when `holder` is dropped and runs the `Drop` code for type `Holder`
    ────╯
    "
    );
}
