//! Tests for the borrow checker: each error it reports, and next to it the nearest programs
//! that have to be accepted.

use crate::{assert_error, runner::assert_output};

#[test]
fn second_mutable_borrow_while_the_first_is_used_later() {
    assert_error!(
        r#"
        fn main() {
            let mut x = 1;
            let a = &mut x;
            let b = &mut x;
            *a = 2;
            *b = 3;
        }
        "#,
        @"
    Error: cannot borrow `x` as mutable more than once at a time
       ╭─[ main.rs:4:13 ]
       │
     4 │     let b = &mut x;
       │             ───┬──
       │                ╰──── second mutable borrow occurs here
       │
       ├─[ main.rs:4:13 ]
       │
     3 │     let a = &mut x;
       │             ───┬──
       │                ╰──── first mutable borrow occurs here
       │
     5 │     *a = 2;
       │     ───┬──
       │        ╰──── first borrow later used here
    ───╯
    "
    );
}

#[test]
fn mutable_borrow_while_borrowed_as_immutable() {
    assert_error!(
        r#"
        fn main() {
            let mut x = 1;
            let r = &x;
            let m = &mut x;
            *m = 2;
            println!("{}", r);
        }
        "#,
        @r#"
    Error: cannot borrow `x` as mutable because it is also borrowed as immutable
       ╭─[ main.rs:4:13 ]
       │
     4 │     let m = &mut x;
       │             ───┬──
       │                ╰──── mutable borrow occurs here
       │
       ├─[ main.rs:4:13 ]
       │
     3 │     let r = &x;
       │             ─┬
       │              ╰── immutable borrow occurs here
       │
     6 │     println!("{}", r);
       │     ───┬───
       │        ╰───── immutable borrow later used here
    ───╯
    "#
    );
}

#[test]
fn immutable_borrow_while_borrowed_as_mutable() {
    assert_error!(
        r#"
        fn main() {
            let mut x = 1;
            let m = &mut x;
            let r = &x;
            *m = 2;
            println!("{}", r);
        }
        "#,
        @"
    Error: cannot borrow `x` as immutable because it is also borrowed as mutable
       ╭─[ main.rs:4:13 ]
       │
     4 │     let r = &x;
       │             ─┬
       │              ╰── immutable borrow occurs here
       │
       ├─[ main.rs:4:13 ]
       │
     3 │     let m = &mut x;
       │             ───┬──
       │                ╰──── mutable borrow occurs here
       │
     5 │     *m = 2;
       │     ───┬──
       │        ╰──── mutable borrow later used here
    ───╯
    "
    );
}

#[test]
fn use_while_mutably_borrowed() {
    assert_error!(
        r#"
        fn main() {
            let mut x = 1;
            let m = &mut x;
            let y = x;
            *m = 2;
            println!("{}", y);
        }
        "#,
        @"
    Error: cannot use `x` because it was mutably borrowed
       ╭─[ main.rs:4:13 ]
       │
     4 │     let y = x;
       │             ┬
       │             ╰── use of borrowed `x`
       │
       ├─[ main.rs:4:13 ]
       │
     3 │     let m = &mut x;
       │             ───┬──
       │                ╰──── `x` is borrowed here
       │
     5 │     *m = 2;
       │     ───┬──
       │        ╰──── borrow later used here
    ───╯
    "
    );
}

#[test]
fn move_while_borrowed() {
    assert_error!(
        r#"
        struct S;

        fn touch(_: &S) {}

        fn main() {
            let s = S;
            let r = &s;
            let t = s;
            touch(r);
            touch(&t);
        }
        "#,
        @"
    Error: cannot move out of `s` because it is borrowed
       ╭─[ main.rs:8:13 ]
       │
     8 │     let t = s;
       │             ┬
       │             ╰── move out of `s` occurs here
       │
       ├─[ main.rs:8:13 ]
       │
     7 │     let r = &s;
       │             ─┬
       │              ╰── borrow of `s` occurs here
       │
     9 │     touch(r);
       │           ┬
       │           ╰── borrow later used here
    ───╯
    "
    );
}

#[test]
fn assign_while_borrowed() {
    assert_error!(
        r#"
        fn main() {
            let mut x = 1;
            let r = &x;
            x = 2;
            println!("{}", r);
        }
        "#,
        @r#"
    Error: cannot assign to `x` because it is borrowed
       ╭─[ main.rs:4:5 ]
       │
     4 │     x = 2;
       │     ──┬──
       │       ╰──── `x` is assigned to here but it was already borrowed
       │
       ├─[ main.rs:4:5 ]
       │
     3 │     let r = &x;
       │             ─┬
       │              ╰── `x` is borrowed here
       │
     5 │     println!("{}", r);
       │     ───┬───
       │        ╰───── borrow later used here
    ───╯
    "#
    );
}

#[test]
fn reference_outlives_the_block_of_its_target() {
    assert_error!(
        r#"
        struct S;

        fn touch(_: &S) {}

        fn main() {
            let r;
            {
                let s = S;
                r = &s;
            }
            touch(r);
        }
        "#,
        @"
    Error: `s` does not live long enough
        ╭─[ main.rs:9:13 ]
        │
      9 │         r = &s;
        │             ─┬
        │              ╰── borrowed value does not live long enough
     10 │     }
        │     ┬
        │     ╰── `s` dropped here while still borrowed
     11 │     touch(r);
        │           ┬
        │           ╰── borrow later used here
    ────╯
    "
    );
}

#[test]
fn temporary_dropped_while_borrowed() {
    assert_error!(
        r#"
        struct S;

        fn make() -> S {
            S
        }

        fn touch(_: &S) {}

        fn main() {
            let r;
            r = &make();
            touch(r);
        }
        "#,
        @"
    Error: temporary value dropped while borrowed
        ╭─[ main.rs:11:9 ]
        │
     11 │     r = &make();
        │         ───┬───┬
        │            ╰────── creates a temporary value which is freed while still in use
        │                │
        │                ╰── temporary value is freed at the end of this statement
     12 │     touch(r);
        │           ┬
        │           ╰── borrow later used here
    ────╯
    "
    );
}

#[test]
fn same_field_borrowed_twice() {
    assert_error!(
        r#"
        struct P {
            x: i32,
            y: i32,
        }

        fn main() {
            let mut p = P { x: 1, y: 2 };
            let a = &mut p.x;
            let b = &mut p.x;
            *a = 3;
            *b = 4;
            println!("{}", p.y);
        }
        "#,
        @"
    Error: cannot borrow `p.x` as mutable more than once at a time
        ╭─[ main.rs:9:13 ]
        │
      9 │     let b = &mut p.x;
        │             ────┬───
        │                 ╰───── second mutable borrow occurs here
        │
        ├─[ main.rs:9:13 ]
        │
      8 │     let a = &mut p.x;
        │             ────┬───
        │                 ╰───── first mutable borrow occurs here
        │
     10 │     *a = 3;
        │     ───┬──
        │        ╰──── first borrow later used here
    ────╯
    "
    );
}

#[test]
fn whole_borrowed_while_a_field_is() {
    assert_error!(
        r#"
        struct P {
            x: i32,
        }

        fn main() {
            let mut p = P { x: 1 };
            let a = &mut p.x;
            let whole = &p;
            *a = 3;
            println!("{}", whole.x);
        }
        "#,
        @"
    Error: cannot borrow `p` as immutable because it is also borrowed as mutable
       ╭─[ main.rs:8:17 ]
       │
     8 │     let whole = &p;
       │                 ─┬
       │                  ╰── immutable borrow occurs here
       │
       ├─[ main.rs:8:17 ]
       │
     7 │     let a = &mut p.x;
       │             ────┬───
       │                 ╰───── mutable borrow occurs here
       │
     9 │     *a = 3;
       │     ───┬──
       │        ╰──── mutable borrow later used here
    ───╯
    "
    );
}

#[test]
fn reborrowed_twice_through_a_mutable_reference() {
    assert_error!(
        r#"
        fn bump(r: &mut i32) {
            let a = &mut *r;
            let b = &mut *r;
            *a = 1;
            *b = 2;
        }

        fn main() {
            let mut x = 0;
            bump(&mut x);
        }
        "#,
        @"
    Error: cannot borrow `*r` as mutable more than once at a time
       ╭─[ main.rs:3:13 ]
       │
     3 │     let b = &mut *r;
       │             ───┬───
       │                ╰───── second mutable borrow occurs here
       │
       ├─[ main.rs:3:13 ]
       │
     2 │     let a = &mut *r;
       │             ───┬───
       │                ╰───── first mutable borrow occurs here
       │
     4 │     *a = 1;
       │     ───┬──
       │        ╰──── first borrow later used here
    ───╯
    "
    );
}

#[test]
fn borrow_carried_into_the_next_iteration() {
    assert_error!(
        r#"
        fn main() {
            let mut x = 1;
            let y = 2;
            let mut r = &y;
            let mut i = 0;
            while i < 2 {
                x = 3;
                if i == 0 {
                    r = &x;
                }
                i += 1;
            }
            println!("{}", r);
        }
        "#,
        @r#"
    Error: cannot assign to `x` because it is borrowed
        ╭─[ main.rs:7:9 ]
        │
      7 │         x = 3;
        │         ──┬──
        │           ╰──── `x` is assigned to here but it was already borrowed
        │
      9 │             r = &x;
        │                 ─┬
        │                  ╰── `x` is borrowed here
        │
     13 │     println!("{}", r);
        │     ───┬───
        │        ╰───── borrow later used here
    ────╯
    "#
    );
}

#[test]
fn assign_while_borrowed_by_a_ref_binding() {
    assert_error!(
        r#"
        fn main() {
            let mut pair = (1, 2);
            match pair {
                (ref mut a, _) => {
                    pair.0 = 5;
                    *a = 6;
                }
            }
        }
        "#,
        @"
    Error: cannot assign to `pair.0` because it is borrowed
       ╭─[ main.rs:5:13 ]
       │
     5 │             pair.0 = 5;
       │             ─────┬────
       │                  ╰────── `pair.0` is assigned to here but it was already borrowed
       │
       ├─[ main.rs:5:13 ]
       │
     4 │         (ref mut a, _) => {
       │          ────┬────
       │              ╰────── `pair.0` is borrowed here
       │
     6 │             *a = 6;
       │             ───┬──
       │                ╰──── borrow later used here
    ───╯
    "
    );
}

#[test]
fn assign_through_a_reference_that_is_borrowed() {
    assert_error!(
        r#"
        fn set(r: &mut i32) {
            let a = &*r;
            *r = 1;
            println!("{}", a);
        }

        fn main() {
            let mut x = 0;
            set(&mut x);
        }
        "#,
        @r#"
    Error: cannot assign to `*r` because it is borrowed
       ╭─[ main.rs:3:5 ]
       │
     3 │     *r = 1;
       │     ───┬──
       │        ╰──── `*r` is assigned to here but it was already borrowed
       │
       ├─[ main.rs:3:5 ]
       │
     2 │     let a = &*r;
       │             ─┬─
       │              ╰─── `*r` is borrowed here
       │
     4 │     println!("{}", a);
       │     ───┬───
       │        ╰───── borrow later used here
    ───╯
    "#
    );
}

#[test]
fn reference_in_a_tuple_keeps_the_borrow() {
    assert_error!(
        r#"
        fn main() {
            let mut x = 1;
            let pair = (&x, 2);
            x = 3;
            println!("{}", pair.0);
        }
        "#,
        @r#"
    Error: cannot assign to `x` because it is borrowed
       ╭─[ main.rs:4:5 ]
       │
     4 │     x = 3;
       │     ──┬──
       │       ╰──── `x` is assigned to here but it was already borrowed
       │
       ├─[ main.rs:4:5 ]
       │
     3 │     let pair = (&x, 2);
       │                 ─┬
       │                  ╰── `x` is borrowed here
       │
     5 │     println!("{}", pair.0);
       │     ───┬───
       │        ╰───── borrow later used here
    ───╯
    "#
    );
}

#[test]
fn mutable_borrows_one_after_another() {
    assert_output(
        r#"
        fn main() {
            let mut x = 1;
            let a = &mut x;
            *a = 2;
            let b = &mut x;
            *b = 3;
            println!("{}", x);
        }
        "#,
        "3",
    );
}

#[test]
fn borrow_ends_at_its_last_use() {
    assert_output(
        r#"
        fn main() {
            let mut x = 1;
            let r = &x;
            println!("{}", r);
            let m = &mut x;
            *m = 2;
            x = 3;
            println!("{}", x);
        }
        "#,
        "
        1
        3
        ",
    );
}

#[test]
fn shared_borrows_together() {
    assert_output(
        r#"
        fn main() {
            let x = 1;
            let a = &x;
            let b = &x;
            let y = x;
            println!("{} {} {}", a, b, y);
        }
        "#,
        "1 1 1",
    );
}

#[test]
fn move_after_the_last_use_of_the_borrow() {
    assert_output(
        r#"
        struct S(u32);

        fn touch(s: &S) -> u32 {
            s.0
        }

        fn main() {
            let s = S(7);
            let r = &s;
            println!("{}", touch(r));
            let t = s;
            println!("{}", touch(&t));
        }
        "#,
        "
        7
        7
        ",
    );
}

#[test]
fn different_fields_borrowed_together() {
    assert_output(
        r#"
        struct P {
            x: i32,
            y: i32,
        }

        fn main() {
            let mut p = P { x: 1, y: 2 };
            let a = &mut p.x;
            let b = &mut p.y;
            *a = 3;
            *b = 4;
            println!("{} {}", p.x, p.y);
        }
        "#,
        "3 4",
    );
}

#[test]
fn different_tuple_fields_borrowed_together() {
    assert_output(
        r#"
        fn main() {
            let mut pair = (1, 2);
            let (a, b) = (&mut pair.0, &mut pair.1);
            *a = 3;
            *b = 4;
            println!("{} {}", pair.0, pair.1);
        }
        "#,
        "3 4",
    );
}

#[test]
fn receiver_is_only_reserved_while_arguments_are_evaluated() {
    assert_output(
        r#"
        extern crate alloc;

        use alloc::vec::Vec;

        fn main() {
            let mut v = Vec::new();
            v.push(v.len());
            v.push(v.len());
            println!("{} {}", v[0], v[1]);
        }
        "#,
        "0 1",
    );
}

#[test]
fn compound_assignment_reads_its_own_place() {
    assert_output(
        r#"
        fn main() {
            let mut x = 1;
            x += x;
            x += x + 1;
            println!("{}", x);
        }
        "#,
        "5",
    );
}

#[test]
fn reassigned_reference_lets_go_of_the_old_borrow() {
    assert_output(
        r#"
        fn main() {
            let mut a = 1;
            let mut b = 2;
            let mut r = &mut a;
            *r = 3;
            r = &mut b;
            a = 5;
            *r = 4;
            println!("{} {}", a, b);
        }
        "#,
        "5 4",
    );
}

#[test]
fn borrow_renewed_in_every_iteration() {
    assert_output(
        r#"
        fn main() {
            let mut x = 0;
            let mut i = 0;
            while i < 3 {
                let r = &mut x;
                *r += i;
                i += 1;
            }
            println!("{}", x);
        }
        "#,
        "3",
    );
}

#[test]
fn borrow_not_used_on_the_path_that_assigns() {
    assert_output(
        r#"
        fn main() {
            let mut a = 1;
            let p = &mut a;
            if *p > 5 {
                a = 6;
                return;
            }
            *p = 2;
            println!("{}", a);
        }
        "#,
        "2",
    );
}

#[test]
fn reference_to_a_value_that_lives_long_enough() {
    assert_output(
        r#"
        fn main() {
            let x = 1;
            let r;
            {
                let y = &x;
                r = y;
            }
            println!("{}", r);
        }
        "#,
        "1",
    );
}

#[test]
fn temporary_lives_as_long_as_its_let() {
    assert_output(
        r#"
        struct S(u32);

        fn make() -> S {
            S(3)
        }

        fn main() {
            let r = &make();
            let n = &5;
            println!("{} {}", r.0, n);
        }
        "#,
        "3 5",
    );
}

#[test]
fn reborrows_one_after_another() {
    assert_output(
        r#"
        fn bump(r: &mut i32) {
            let a = &mut *r;
            *a += 1;
            let b = &mut *r;
            *b += 1;
            *r += 1;
        }

        fn main() {
            let mut x = 0;
            bump(&mut x);
            println!("{}", x);
        }
        "#,
        "3",
    );
}

#[test]
fn ref_bindings_of_different_fields() {
    assert_output(
        r#"
        fn main() {
            let mut pair = (1, 2);
            let (ref mut a, ref mut b) = pair;
            *a = 3;
            *b = 4;
            println!("{} {}", pair.0, pair.1);
        }
        "#,
        "3 4",
    );
}

#[test]
fn matching_through_a_mutable_reference() {
    assert_output(
        r#"
        fn swap(pair: &mut (i32, i32)) {
            let (a, b) = pair;
            let t = *a;
            *a = *b;
            *b = t;
        }

        fn main() {
            let mut pair = (1, 2);
            swap(&mut pair);
            println!("{} {}", pair.0, pair.1);
        }
        "#,
        "2 1",
    );
}

#[test]
fn raw_pointers_are_not_tracked() {
    assert_output(
        r#"
        fn main() {
            let mut x = 1;
            let p = &raw mut x;
            x = 2;
            unsafe {
                *p += 1;
            }
            println!("{}", x);
        }
        "#,
        "3",
    );
}

/// `rustc` puts the `2` in a static, so the reference stays good.
#[test]
fn reference_to_a_constant_is_not_a_borrow_error() {
    assert_output(
        r#"
        fn main() {
            let mut r = &1;
            let c = *r > 0;
            if c {
                r = &2;
            }
            println!("{}", r);
        }
        "#,
        "2",
    );
}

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
fn element_borrowed_while_the_vector_grows() {
    assert_error!(
        r#"
        extern crate alloc;

        use alloc::vec::Vec;

        fn main() {
            let mut v = Vec::new();
            v.push(1);
            let first = &v[0];
            v.push(2);
            println!("{}", first);
        }
        "#,
        @r#"
    Error: cannot borrow `v` as mutable because it is also borrowed as immutable
        ╭─[ main.rs:9:5 ]
        │
      9 │     v.push(2);
        │     ┬
        │     ╰── mutable borrow occurs here
        │
        ├─[ main.rs:9:5 ]
        │
      8 │     let first = &v[0];
        │                  ┬
        │                  ╰── immutable borrow occurs here
        │
     10 │     println!("{}", first);
        │     ───┬───
        │        ╰───── immutable borrow later used here
    ────╯
    "#
    );
}

#[test]
fn method_result_keeps_the_receiver_mutably_borrowed() {
    assert_error!(
        r#"
        struct S {
            x: u32,
        }

        impl S {
            fn get_mut(&mut self) -> &mut u32 {
                &mut self.x
            }
        }

        fn main() {
            let mut s = S { x: 1 };
            let a = s.get_mut();
            let b = s.get_mut();
            *a = 2;
            *b = 3;
        }
        "#,
        @"
    Error: cannot borrow `s` as mutable more than once at a time
        ╭─[ main.rs:14:13 ]
        │
     14 │     let b = s.get_mut();
        │             ┬
        │             ╰── second mutable borrow occurs here
        │
        ├─[ main.rs:14:13 ]
        │
     13 │     let a = s.get_mut();
        │             ┬
        │             ╰── first mutable borrow occurs here
        │
     15 │     *a = 2;
        │     ───┬──
        │        ╰──── first borrow later used here
    ────╯
    "
    );
}

#[test]
fn method_result_keeps_the_receiver_borrowed() {
    assert_error!(
        r#"
        struct S {
            x: u32,
        }

        impl S {
            fn get(&self) -> &u32 {
                &self.x
            }
        }

        fn main() {
            let mut s = S { x: 1 };
            let r = s.get();
            s.x = 2;
            println!("{}", r);
        }
        "#,
        @r#"
    Error: cannot assign to `s.x` because it is borrowed
        ╭─[ main.rs:14:5 ]
        │
     14 │     s.x = 2;
        │     ───┬───
        │        ╰───── `s.x` is assigned to here but it was already borrowed
        │
        ├─[ main.rs:14:5 ]
        │
     13 │     let r = s.get();
        │             ┬
        │             ╰── `s` is borrowed here
        │
     15 │     println!("{}", r);
        │     ───┬───
        │        ╰───── borrow later used here
    ────╯
    "#
    );
}

#[test]
fn result_borrows_from_every_argument_with_its_lifetime() {
    assert_error!(
        r#"
        fn longest<'a>(a: &'a u32, b: &'a u32) -> &'a u32 {
            if *a > *b { a } else { b }
        }

        fn main() {
            let a = 1;
            let r;
            {
                let b = 2;
                r = longest(&a, &b);
            }
            println!("{}", r);
        }
        "#,
        @r#"
    Error: `b` does not live long enough
        ╭─[ main.rs:10:25 ]
        │
     10 │         r = longest(&a, &b);
        │                         ─┬
        │                          ╰── borrowed value does not live long enough
     11 │     }
        │     ┬
        │     ╰── `b` dropped here while still borrowed
     12 │     println!("{}", r);
        │     ───┬───
        │        ╰───── borrow later used here
    ────╯
    "#
    );
}

#[test]
fn generic_function_passes_the_borrow_on() {
    assert_error!(
        r#"
        fn id<T>(value: T) -> T {
            value
        }

        fn main() {
            let mut x = 1;
            let r = id(&x);
            x = 2;
            println!("{}", r);
        }
        "#,
        @r#"
    Error: cannot assign to `x` because it is borrowed
       ╭─[ main.rs:8:5 ]
       │
     8 │     x = 2;
       │     ──┬──
       │       ╰──── `x` is assigned to here but it was already borrowed
       │
       ├─[ main.rs:8:5 ]
       │
     7 │     let r = id(&x);
       │                ─┬
       │                 ╰── `x` is borrowed here
       │
     9 │     println!("{}", r);
       │     ───┬───
       │        ╰───── borrow later used here
    ───╯
    "#
    );
}

#[test]
fn argument_has_to_be_borrowed_for_static() {
    assert_error!(
        r#"
        fn keep(_: &'static u32) {}

        fn main() {
            let x = 1;
            keep(&x);
        }
        "#,
        @"
    Error: `x` does not live long enough
       ╭─[ main.rs:5:10 ]
       │
     5 │     keep(&x);
       │          ─┬
       │           ╰── borrowed value does not live long enough
     6 │ }
       │ ┬
       │ ╰── `x` dropped here while still borrowed
    ───╯
    "
    );
}

#[test]
fn argument_cannot_take_a_shorter_borrow() {
    assert_error!(
        r#"
        fn replace<'a>(mut r: &'a u32) -> u32 {
            let local = 1;
            r = &local;
            *r
        }

        fn main() {
            println!("{}", replace(&2));
        }
        "#,
        @"
    Error: `local` does not live long enough
       ╭─[ main.rs:3:9 ]
       │
     3 │     r = &local;
       │         ───┬──
       │            ╰──── borrowed value does not live long enough
       │
     5 │ }
       │ ┬
       │ ╰── `local` dropped here while still borrowed
    ───╯
    "
    );
}

#[test]
fn returns_reference_to_local() {
    assert_error!(
        r#"
        fn make(v: &u32) -> &u32 {
            let copy = *v;
            &copy
        }

        fn main() {
            println!("{}", make(&1));
        }
        "#,
        @"
    Error: cannot return reference to local variable `copy`
       ╭─[ main.rs:3:5 ]
       │
     3 │     &copy
       │     ──┬──
       │       ╰──── returns a reference to data owned by the current function
    ───╯
    "
    );
}

#[test]
fn returns_value_referencing_local() {
    assert_error!(
        r#"
        fn make(v: &u32) -> (&u32, u32) {
            let copy = *v;
            (&copy, 2)
        }

        fn main() {
            println!("{}", make(&1).1);
        }
        "#,
        @"
    Error: cannot return value referencing local variable `copy`
       ╭─[ main.rs:3:5 ]
       │
     3 │     (&copy, 2)
       │     ───┬─┬────
       │        │ ╰────── returns a value referencing data owned by the current function
       │        │
       │        ╰──────── `copy` is borrowed here
    ───╯
    "
    );
}

#[test]
fn returns_reference_to_parameter() {
    assert_error!(
        r#"
        fn make<'a>(value: u32, _other: &'a u32) -> &'a u32 {
            &value
        }

        fn main() {
            println!("{}", make(1, &2));
        }
        "#,
        @"
    Error: cannot return reference to function parameter `value`
       ╭─[ main.rs:2:5 ]
       │
     2 │     &value
       │     ───┬──
       │        ╰──── returns a reference to data owned by the current function
    ───╯
    "
    );
}

#[test]
fn returns_reference_to_temporary() {
    assert_error!(
        r#"
        struct S(u32);

        fn build() -> S {
            S(1)
        }

        fn make(_v: &u32) -> &S {
            &build()
        }

        fn main() {
            println!("{}", make(&1).0);
        }
        "#,
        @"
    Error: cannot return reference to temporary value
       ╭─[ main.rs:8:5 ]
       │
     8 │     &build()
       │     ────┬───
       │         ╰───── returns a reference to data owned by the current function
    ───╯
    "
    );
}

#[test]
fn returns_result_of_a_call_that_borrows_a_local() {
    assert_error!(
        r#"
        fn id(v: &u32) -> &u32 {
            v
        }

        fn make(v: &u32) -> &u32 {
            let copy = *v;
            id(&copy)
        }

        fn main() {
            println!("{}", make(&1));
        }
        "#,
        @"
    Error: cannot return value referencing local variable `copy`
       ╭─[ main.rs:7:5 ]
       │
     7 │     id(&copy)
       │     ────┬┬───
       │         ╰────── returns a value referencing data owned by the current function
       │          │
       │          ╰───── `copy` is borrowed here
    ───╯
    "
    );
}

#[test]
fn result_only_borrows_from_arguments_with_its_lifetime() {
    assert_output(
        r#"
        fn pick<'a, 'b>(a: &'a u32, _b: &'b u32) -> &'a u32 {
            a
        }

        fn first<T, U>(a: T, _b: U) -> T {
            a
        }

        fn main() {
            let a = 1;
            let r;
            let s;
            {
                let b = 2;
                r = pick(&a, &b);
                s = first(&a, &b);
            }
            println!("{} {}", r, s);
        }
        "#,
        "1 1",
    );
}

#[test]
fn method_results_one_after_another() {
    assert_output(
        r#"
        struct S {
            x: u32,
            y: u32,
        }

        impl S {
            fn get(&self) -> &u32 {
                &self.x
            }

            fn get_mut(&mut self) -> &mut u32 {
                &mut self.x
            }
        }

        fn main() {
            let mut s = S { x: 1, y: 2 };
            let a = s.get_mut();
            *a = 3;
            let b = s.get_mut();
            *b += 1;
            let r = s.get();
            let y = s.y;
            println!("{} {}", r, y);
            s.x = 5;
            println!("{}", s.x);
        }
        "#,
        "
        4 2
        5
        ",
    );
}

#[test]
fn values_copied_out_of_a_vector() {
    assert_output(
        r#"
        extern crate alloc;

        use alloc::vec::Vec;

        fn main() {
            let mut v = Vec::new();
            v.push(1);
            let first = v[0];
            v.push(first + 1);
            v[0] = v[1] + 5;
            let last = &v[1];
            println!("{} {} {}", v[0], last, v.len());
        }
        "#,
        "7 2 2",
    );
}

#[test]
fn returns_reborrow_of_an_argument() {
    assert_output(
        r#"
        fn first(pair: &mut (u32, u32)) -> &mut u32 {
            &mut pair.0
        }

        fn larger<'a>(a: &'a u32, b: &'a u32) -> &'a u32 {
            let local = *a;
            if local > *b { a } else { b }
        }

        fn main() {
            let mut pair = (1, 2);
            *first(&mut pair) = 5;
            println!("{} {}", pair.0, larger(&pair.0, &pair.1));
        }
        "#,
        "5 5",
    );
}

#[test]
fn borrow_passed_to_a_call_ends_with_the_call() {
    assert_output(
        r#"
        fn read(v: &u32) -> u32 {
            *v
        }

        fn bump(v: &mut u32) {
            *v += 1;
        }

        fn main() {
            let mut x = 1;
            let n = read(&x);
            bump(&mut x);
            bump(&mut x);
            x += n;
            println!("{}", x);
        }
        "#,
        "4",
    );
}

#[test]
fn struct_keeps_what_its_field_borrows() {
    assert_error!(
        r#"
        struct Holder<'a> {
            value: &'a mut u32,
        }

        fn main() {
            let mut x = 1;
            let h = Holder { value: &mut x };
            x = 2;
            *h.value += 1;
        }
        "#,
        @"
    Error: cannot assign to `x` because it is borrowed
       ╭─[ main.rs:8:5 ]
       │
     8 │     x = 2;
       │     ──┬──
       │       ╰──── `x` is assigned to here but it was already borrowed
       │
       ├─[ main.rs:8:5 ]
       │
     7 │     let h = Holder { value: &mut x };
       │                             ───┬──
       │                                ╰──── `x` is borrowed here
       │
     9 │     *h.value += 1;
       │     ────┬───
       │         ╰───── borrow later used here
    ───╯
    "
    );
}

#[test]
fn enum_keeps_what_its_payload_borrows() {
    assert_error!(
        r#"
        fn main() {
            let mut x = 1;
            let o = Some(&x);
            x = 2;
            if let Some(r) = o {
                println!("{}", r);
            }
        }
        "#,
        @"
    Error: cannot assign to `x` because it is borrowed
       ╭─[ main.rs:4:5 ]
       │
     4 │     x = 2;
       │     ──┬──
       │       ╰──── `x` is assigned to here but it was already borrowed
       │
       ├─[ main.rs:4:5 ]
       │
     3 │     let o = Some(&x);
       │                  ─┬
       │                   ╰── `x` is borrowed here
       │
     5 │     if let Some(r) = o {
       │                      ┬
       │                      ╰── borrow later used here
    ───╯
    "
    );
}

#[test]
fn binding_taken_out_of_an_enum_keeps_the_borrow() {
    assert_error!(
        r#"
        fn main() {
            let mut x = 1;
            let o = Some(&mut x);
            if let Some(r) = o {
                x = 2;
                *r = 3;
            }
        }
        "#,
        @"
    Error: cannot assign to `x` because it is borrowed
       ╭─[ main.rs:5:9 ]
       │
     5 │         x = 2;
       │         ──┬──
       │           ╰──── `x` is assigned to here but it was already borrowed
       │
       ├─[ main.rs:5:9 ]
       │
     3 │     let o = Some(&mut x);
       │                  ───┬──
       │                     ╰──── `x` is borrowed here
       │
     6 │         *r = 3;
       │         ───┬──
       │            ╰──── borrow later used here
    ───╯
    "
    );
}

#[test]
fn vector_grows_while_it_is_iterated() {
    assert_error!(
        r#"
        extern crate alloc;

        use alloc::vec::Vec;

        fn main() {
            let mut v = Vec::new();
            v.push(1);
            for x in v.iter() {
                v.push(*x);
            }
        }
        "#,
        @"
    Error: cannot borrow `v` as mutable because it is also borrowed as immutable
       ╭─[ main.rs:9:9 ]
       │
     9 │         v.push(*x);
       │         ┬
       │         ╰── mutable borrow occurs here
       │
       ├─[ main.rs:9:9 ]
       │
     8 │     for x in v.iter() {
       │              ┬
       │              ╰── immutable borrow occurs here
     9 │         v.push(*x);
       │                ─┬
       │                 ╰── immutable borrow later used here
    ───╯
    "
    );
}

#[test]
fn vector_grows_inside_a_loop_over_a_reference_to_it() {
    assert_error!(
        r#"
        extern crate alloc;

        use alloc::vec::Vec;

        fn main() {
            let mut v = Vec::new();
            v.push(1);
            for x in &v {
                v.push(*x);
            }
        }
        "#,
        @"
    Error: cannot borrow `v` as mutable because it is also borrowed as immutable
       ╭─[ main.rs:9:9 ]
       │
     9 │         v.push(*x);
       │         ┬
       │         ╰── mutable borrow occurs here
       │
       ├─[ main.rs:9:9 ]
       │
     8 │     for x in &v {
       │              ─┬
       │               ╰── immutable borrow occurs here
     9 │         v.push(*x);
       │                ─┬
       │                 ╰── immutable borrow later used here
    ───╯
    "
    );
}

#[test]
fn item_of_an_iterator_keeps_the_vector_borrowed() {
    assert_error!(
        r#"
        extern crate alloc;

        use alloc::vec::Vec;

        fn main() {
            let mut v = Vec::new();
            v.push(1);
            let mut items = v.iter();
            let first = items.next();
            v.push(2);
            println!("{:?}", first);
        }
        "#,
        @r#"
    Error: cannot borrow `v` as mutable because it is also borrowed as immutable
        ╭─[ main.rs:10:5 ]
        │
     10 │     v.push(2);
        │     ┬
        │     ╰── mutable borrow occurs here
        │
        ├─[ main.rs:10:5 ]
        │
      8 │     let mut items = v.iter();
        │                     ┬
        │                     ╰── immutable borrow occurs here
        │
     11 │     println!("{:?}", first);
        │     ───┬───
        │        ╰───── immutable borrow later used here
    ────╯
    "#
    );
}

#[test]
fn method_returns_the_borrow_its_type_holds() {
    assert_error!(
        r#"
        struct Holder<'a> {
            value: &'a u32,
        }

        impl<'a> Holder<'a> {
            fn get(&self) -> &'a u32 {
                self.value
            }
        }

        fn main() {
            let mut x = 1;
            let r = {
                let h = Holder { value: &x };
                h.get()
            };
            x = 2;
            println!("{}", r);
        }
        "#,
        @r#"
    Error: cannot assign to `x` because it is borrowed
        ╭─[ main.rs:17:5 ]
        │
     17 │     x = 2;
        │     ──┬──
        │       ╰──── `x` is assigned to here but it was already borrowed
        │
        ├─[ main.rs:17:5 ]
        │
     14 │         let h = Holder { value: &x };
        │                                 ─┬
        │                                  ╰── `x` is borrowed here
        │
     18 │     println!("{}", r);
        │     ───┬───
        │        ╰───── borrow later used here
    ────╯
    "#
    );
}

#[test]
fn lifetime_of_a_struct_behind_a_mutable_reference_is_exact() {
    assert_error!(
        r#"
        struct Holder<'a> {
            value: &'a u32,
        }

        fn store<'a>(holder: &mut Holder<'a>, value: &'a u32) {
            holder.value = value;
        }

        fn main() {
            let a = 1;
            let mut h = Holder { value: &a };
            {
                let b = 2;
                store(&mut h, &b);
            }
            println!("{}", h.value);
        }
        "#,
        @r#"
    Error: `b` does not live long enough
        ╭─[ main.rs:14:23 ]
        │
     14 │         store(&mut h, &b);
        │                       ─┬
        │                        ╰── borrowed value does not live long enough
     15 │     }
        │     ┬
        │     ╰── `b` dropped here while still borrowed
     16 │     println!("{}", h.value);
        │     ───┬───
        │        ╰───── borrow later used here
    ────╯
    "#
    );
}

#[test]
fn returns_struct_referencing_local() {
    assert_error!(
        r#"
        struct Holder<'a> {
            value: &'a u32,
        }

        fn make<'a>() -> Holder<'a> {
            let x = 1;
            Holder { value: &x }
        }

        fn main() {
            println!("{}", make().value);
        }
        "#,
        @"
    Error: cannot return value referencing local variable `x`
       ╭─[ main.rs:7:5 ]
       │
     7 │     Holder { value: &x }
       │     ──────────┬──────┬──
       │               ╰─────────── returns a value referencing data owned by the current function
       │                      │
       │                      ╰──── `x` is borrowed here
    ───╯
    "
    );
}

#[test]
fn closure_keeps_what_it_captures_borrowed() {
    assert_error!(
        r#"
        fn main() {
            let mut x = 1;
            let c = || x + 1;
            x = 2;
            println!("{}", c());
        }
        "#,
        @r#"
    Error: cannot assign to `x` because it is borrowed
       ╭─[ main.rs:4:5 ]
       │
     4 │     x = 2;
       │     ──┬──
       │       ╰──── `x` is assigned to here but it was already borrowed
       │
       ├─[ main.rs:4:5 ]
       │
     3 │     let c = || x + 1;
       │             ────┬───
       │                 ╰───── `x` is borrowed here
       │
     5 │     println!("{}", c());
       │                    ┬
       │                    ╰── borrow later used here
    ───╯
    "#
    );
}

#[test]
fn closure_keeps_what_it_changes_mutably_borrowed() {
    assert_error!(
        r#"
        fn main() {
            let mut x = 1;
            let mut inc = || x += 1;
            let r = &x;
            inc();
            println!("{}", r);
        }
        "#,
        @"
    Error: cannot borrow `x` as immutable because it is also borrowed as mutable
       ╭─[ main.rs:4:13 ]
       │
     4 │     let r = &x;
       │             ─┬
       │              ╰── immutable borrow occurs here
       │
       ├─[ main.rs:4:13 ]
       │
     3 │     let mut inc = || x += 1;
       │                   ────┬────
       │                       ╰────── mutable borrow occurs here
       │
     5 │     inc();
       │     ─┬─
       │      ╰─── mutable borrow later used here
    ───╯
    "
    );
}

#[test]
fn move_closure_keeps_the_reference_it_took() {
    assert_error!(
        r#"
        fn main() {
            let mut x = 1;
            let r = &mut x;
            let mut inc = move || *r += 1;
            x = 5;
            inc();
        }
        "#,
        @"
    Error: cannot assign to `x` because it is borrowed
       ╭─[ main.rs:5:5 ]
       │
     5 │     x = 5;
       │     ──┬──
       │       ╰──── `x` is assigned to here but it was already borrowed
       │
       ├─[ main.rs:5:5 ]
       │
     3 │     let r = &mut x;
       │             ───┬──
       │                ╰──── `x` is borrowed here
       │
     6 │     inc();
       │     ─┬─
       │      ╰─── borrow later used here
    ───╯
    "
    );
}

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
fn struct_borrow_ends_with_its_last_use() {
    assert_output(
        r#"
        struct Holder<'a> {
            value: &'a mut u32,
        }

        struct Pair<'a, 'b> {
            first: &'a u32,
            second: &'b mut u32,
        }

        fn wrap<'a>(value: &'a mut u32) -> Holder<'a> {
            Holder { value }
        }

        fn main() {
            let mut x = 1;
            let h = Holder { value: &mut x };
            *h.value += 1;
            x += 10;
            {
                let h = wrap(&mut x);
                *h.value += 100;
            }
            let mut y = 1000;
            let pair = Pair {
                first: &x,
                second: &mut y,
            };
            *pair.second += *pair.first;
            let first = pair.first;
            y += 1;
            println!("{} {} {}", x, y, first);
        }
        "#,
        "112 1113 112",
    );
}

#[test]
fn borrow_in_an_enum_ends_with_its_last_use() {
    assert_output(
        r#"
        enum Either<'a> {
            Shared(&'a u32),
            Unique(&'a mut u32),
        }

        fn main() {
            let mut x = 1;
            let o = Some(&mut x);
            if let Some(r) = o {
                *r += 1;
            }
            x += 10;
            let e = Either::Unique(&mut x);
            match e {
                Either::Shared(r) => println!("{}", r),
                Either::Unique(r) => *r += 100,
            }
            x += 1000;
            let e = Either::Shared(&x);
            if let Either::Shared(r) = e {
                println!("{}", r);
            }
        }
        "#,
        "1112",
    );
}

#[test]
fn vector_changes_after_the_loop_over_it() {
    assert_output(
        r#"
        extern crate alloc;

        use alloc::vec::Vec;

        fn main() {
            let mut v = Vec::new();
            v.push(1);
            v.push(2);
            let mut sum = 0;
            for x in v.iter() {
                sum += *x;
            }
            v.push(sum);
            for x in &mut v {
                *x += 1;
            }
            let first = v.iter().next().copied();
            v.push(0);
            println!("{:?} {}", first, v.len());
        }
        "#,
        "Some(2) 4",
    );
}

#[test]
fn closure_borrow_ends_with_its_last_call() {
    assert_output(
        r#"
        fn main() {
            let mut x = 1;
            let c = || x + 1;
            let n = c();
            x += n;
            let mut inc = || x += 10;
            inc();
            inc();
            let r = &x;
            println!("{}", r);
        }
        "#,
        "23",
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
fn match_on_a_mutably_borrowed_enum() {
    assert_error!(
        r#"
        fn main() {
            let mut value = Some(1);
            let r = &mut value;
            match value {
                Some(_) => println!("some"),
                None => println!("none"),
            }
            *r = None;
        }
        "#,
        @"
    Error: cannot use `value` because it was mutably borrowed
       ╭─[ main.rs:4:11 ]
       │
     4 │     match value {
       │           ──┬──
       │             ╰──── use of borrowed `value`
       │
       ├─[ main.rs:4:11 ]
       │
     3 │     let r = &mut value;
       │             ─────┬────
       │                  ╰────── `value` is borrowed here
       │
     8 │     *r = None;
       │     ────┬────
       │         ╰────── borrow later used here
    ───╯
    "
    );
}

#[test]
fn match_with_a_literal_on_a_mutably_borrowed_value() {
    assert_error!(
        r#"
        fn main() {
            let mut value = 1;
            let r = &mut value;
            match value {
                1 => println!("one"),
                _ => println!("other"),
            }
            *r = 2;
        }
        "#,
        @"
    Error: cannot use `value` because it was mutably borrowed
       ╭─[ main.rs:4:11 ]
       │
     4 │     match value {
       │           ──┬──
       │             ╰──── use of borrowed `value`
       │
       ├─[ main.rs:4:11 ]
       │
     3 │     let r = &mut value;
       │             ─────┬────
       │                  ╰────── `value` is borrowed here
       │
     8 │     *r = 2;
       │     ───┬──
       │        ╰──── borrow later used here
    ───╯
    "
    );
}

#[test]
fn match_on_a_value_borrowed_as_immutable() {
    assert_output(
        r#"
        fn main() {
            let mut pair = (Some(1), 2);
            let r = &pair;
            match pair {
                (Some(1), _) => println!("one"),
                _ => println!("other"),
            }
            println!("{:?}", r);
            let m = &mut pair.1;
            match pair.0 {
                Some(_) => *m += 1,
                None => {}
            }
            println!("{:?}", pair);
        }
        "#,
        "
        one
        (Some(1), 2)
        (Some(1), 3)
        ",
    );
}

#[test]
fn wildcard_pattern_does_not_read_a_borrowed_value() {
    assert_output(
        r#"
        fn main() {
            let mut value = Some(1);
            let r = &mut value;
            match value {
                _ => println!("any"),
            }
            *r = None;
            println!("{:?}", value);
        }
        "#,
        "
        any
        None
        ",
    );
}

#[test]
fn two_fields_of_a_union_borrowed() {
    assert_error!(
        r#"
        union Bits {
            signed: i32,
            unsigned: u32,
        }

        fn main() {
            let mut bits = Bits { signed: -1 };
            let signed = unsafe { &mut bits.signed };
            let unsigned = unsafe { &bits.unsigned };
            *signed = 1;
            println!("{}", unsigned);
        }
        "#,
        @"
    Error: cannot borrow `bits` (via `bits.unsigned`) as immutable because it is also borrowed as mutable (via `bits.signed`)
        ╭─[ main.rs:9:29 ]
        │
      9 │     let unsigned = unsafe { &bits.unsigned };
        │                             ───────┬──────
        │                                    ╰──────── immutable borrow occurs here
        │
        ├─[ main.rs:9:29 ]
        │
      8 │     let signed = unsafe { &mut bits.signed };
        │                           ────────┬───────
        │                                   ╰───────── mutable borrow occurs here
        │
     10 │     *signed = 1;
        │     ─────┬─────
        │          ╰─────── mutable borrow later used here
    ────╯
    "
    );
}

#[test]
fn slice_pattern_binding_used_after_the_array_is_borrowed_again() {
    assert_error!(
        r#"
        fn main() {
            let mut array = [1, 2, 3];
            let [ref mut first, ..] = array;
            let whole = &mut array;
            *first = 5;
            whole[1] = 6;
        }
        "#,
        @"
    Error: cannot borrow `array` as mutable more than once at a time
       ╭─[ main.rs:4:17 ]
       │
     4 │     let whole = &mut array;
       │                 ─────┬────
       │                      ╰────── second mutable borrow occurs here
       │
       ├─[ main.rs:4:17 ]
       │
     3 │     let [ref mut first, ..] = array;
       │          ──────┬──────
       │                ╰──────── first mutable borrow occurs here
       │
     5 │     *first = 5;
       │     ─────┬────
       │          ╰────── first borrow later used here
    ───╯
    "
    );
}

#[test]
fn slice_pattern_binding_of_a_borrowed_slice() {
    assert_error!(
        r#"
        fn main() {
            let mut array = [1, 2, 3];
            let last = match &mut array[..] {
                [.., last] => last,
                [] => return,
            };
            array = [0; 3];
            *last = 5;
        }
        "#,
        @"
    Error: cannot assign to `array` because it is borrowed
       ╭─[ main.rs:7:5 ]
       │
     7 │     array = [0; 3];
       │     ───────┬──────
       │            ╰──────── `array` is assigned to here but it was already borrowed
       │
       ├─[ main.rs:7:5 ]
       │
     3 │     let last = match &mut array[..] {
       │                           ──┬──
       │                             ╰──── `array` is borrowed here
       │
     8 │     *last = 5;
       │     ────┬────
       │         ╰────── borrow later used here
    ───╯
    "
    );
}

#[test]
fn slice_pattern_borrows_disjoint_elements() {
    assert_output(
        r#"
        fn main() {
            let mut array = [1, 2, 3, 4];
            let [ref mut first, ref mut second, ..] = array;
            let [.., ref mut last] = array;
            core::mem::swap(first, second);
            *last += *first;
            println!("{:?}", array);
            let slice = &mut array[..];
            if let [head, tail @ ..] = slice {
                *head += tail.len();
                tail[0] = 0;
            }
            println!("{:?}", array);
        }
        "#,
        "
        [2, 1, 3, 6]
        [5, 0, 3, 6]
        ",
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

#[test]
fn binding_and_its_subpattern_both_borrow_as_mutable() {
    assert_error!(
        r#"
        fn main() {
            let mut value = Some(1);
            if let ref mut whole @ Some(ref mut inner) = value {
                *inner += 1;
                *whole = None;
            }
        }
        "#,
        @"
    Error: cannot borrow value as mutable more than once at a time
       ╭─[ main.rs:3:12 ]
       │
     3 │     if let ref mut whole @ Some(ref mut inner) = value {
       │            ─────────────────┬─────────┬───────
       │                             ╰─────────────────── value is mutably borrowed by `whole` here
       │                                       │
       │                                       ╰───────── value is mutably borrowed by `inner` here
    ───╯
    "
    );
}

#[test]
fn binding_borrows_as_mutable_and_its_subpattern_as_immutable() {
    assert_error!(
        r#"
        fn main() {
            let mut value = Some(1);
            if let ref mut whole @ Some(ref inner) = value {
                *whole = None;
                println!("{}", inner);
            }
        }
        "#,
        @"
    Error: cannot borrow value as immutable because it is also borrowed as mutable
       ╭─[ main.rs:3:12 ]
       │
     3 │     if let ref mut whole @ Some(ref inner) = value {
       │            ───────────────┬─────────┬─────
       │                           ╰───────────────── value is mutably borrowed by `whole` here
       │                                     │
       │                                     ╰─────── value is borrowed by `inner` here
    ───╯
    "
    );
}

#[test]
fn binding_borrows_as_immutable_and_its_subpattern_as_mutable() {
    assert_error!(
        r#"
        fn main() {
            let mut value = Some(1);
            if let ref whole @ Some(ref mut inner) = value {
                *inner += 1;
                println!("{:?}", whole);
            }
        }
        "#,
        @"
    Error: cannot borrow value as mutable because it is also borrowed as immutable
       ╭─[ main.rs:3:12 ]
       │
     3 │     if let ref whole @ Some(ref mut inner) = value {
       │            ───────────────┬───────┬───────
       │                           ╰───────────────── value is borrowed by `whole` here
       │                                   │
       │                                   ╰───────── value is mutably borrowed by `inner` here
    ───╯
    "
    );
}

#[test]
fn binding_borrows_and_its_subpattern_moves() {
    assert_error!(
        r#"
        struct Token;

        fn main() {
            let value = Some(Token);
            if let ref whole @ Some(inner) = value {
                let _moved = inner;
                let _borrowed = whole;
            }
        }
        "#,
        @"
    Error: cannot move out of value because it is borrowed
       ╭─[ main.rs:5:12 ]
       │
     5 │     if let ref whole @ Some(inner) = value {
       │            ───────────┬───────┬───
       │                       ╰───────────── value is borrowed by `whole` here
       │                               │
       │                               ╰───── value is moved into `inner` here
    ───╯
    "
    );
}

#[test]
fn binding_moves_and_its_subpattern_borrows() {
    assert_error!(
        r#"
        struct Token;

        fn main() {
            let value = Some(Token);
            if let whole @ Some(ref inner) = value {
                let _moved = whole;
                let _borrowed = inner;
            }
        }
        "#,
        @"
    Error: borrow of moved value
       ╭─[ main.rs:5:12 ]
       │
     5 │     if let whole @ Some(ref inner) = value {
       │            ───────────┬─────┬─────
       │                       ╰───────────── value moved into `whole` here
       │                             │
       │                             ╰─────── value borrowed here after move
    ───╯
    "
    );
}

#[test]
fn binding_and_its_subpattern_that_do_not_conflict() {
    assert_output(
        r#"
        fn main() {
            let mut value = Some(1);
            if let ref whole @ Some(ref inner) = value {
                println!("{:?} {}", whole, inner);
            }
            if let whole @ Some(ref inner) = value {
                println!("{:?} {}", whole, inner);
            }
            if let ref mut whole @ Some(_) = value {
                *whole = None;
            }
            println!("{:?}", value);
        }
        "#,
        "
        Some(1) 1
        Some(1) 1
        None
        ",
    );
}

#[test]
fn binding_copies_what_its_subpattern_borrows_as_mutable() {
    assert_error!(
        r#"
        fn main() {
            let mut value = Some(1);
            if let whole @ Some(ref mut inner) = value {
                *inner += 1;
                println!("{:?}", whole);
            }
        }
        "#,
        @"
    Error: cannot use `value` because it was mutably borrowed
       ╭─[ main.rs:3:12 ]
       │
     3 │     if let whole @ Some(ref mut inner) = value {
       │            ─────────────┬─────┬───────
       │                         ╰─────────────── use of borrowed `value`
       │                               │
       │                               ╰───────── `value` is borrowed here
    ───╯
    "
    );
}

#[test]
fn reference_returned_for_another_lifetime() {
    assert_error!(
        r#"
        fn pick<'a, 'b>(x: &'a u32, _y: &'b u32) -> &'b u32 {
            x
        }

        fn main() {
            println!("{}", pick(&1, &2));
        }
        "#,
        @"
    Error: lifetime may not live long enough
       ╭─[ main.rs:2:5 ]
       │
     2 │     x
       │     ┬
       │     ╰── this requires that `'a` must outlive `'b`
    ───╯
    "
    );
}

#[test]
fn field_returned_for_another_lifetime() {
    assert_error!(
        r#"
        struct Holder<'a> {
            value: &'a u32,
        }

        fn pick<'a, 'b>(holder: Holder<'a>, _y: &'b u32) -> &'b u32 {
            holder.value
        }

        fn main() {
            println!("{}", pick(Holder { value: &1 }, &2));
        }
        "#,
        @"
    Error: lifetime may not live long enough
       ╭─[ main.rs:6:5 ]
       │
     6 │     holder.value
       │     ──────┬─────
       │           ╰─────── this requires that `'a` must outlive `'b`
    ───╯
    "
    );
}

#[test]
fn reference_returned_as_static() {
    assert_error!(
        r#"
        fn forever<'a>(x: &'a u32) -> &'static u32 {
            x
        }

        fn main() {
            println!("{}", forever(&1));
        }
        "#,
        @"
    Error: lifetime may not live long enough
       ╭─[ main.rs:2:5 ]
       │
     2 │     x
       │     ┬
       │     ╰── this requires that `'a` must outlive `'static`
    ───╯
    "
    );
}

#[test]
fn method_returns_an_argument_for_the_lifetime_of_the_receiver() {
    assert_error!(
        r#"
        struct Counter(u32);

        impl Counter {
            fn pick(&self, other: &u32) -> &u32 {
                other
            }
        }

        fn main() {
            println!("{}", Counter(1).pick(&2));
        }
        "#,
        @"
    Error: lifetime may not live long enough
       ╭─[ main.rs:5:9 ]
       │
     5 │         other
       │         ──┬──
       │           ╰──── this requires that `'2` must outlive `'1`
    ───╯
    "
    );
}

#[test]
fn method_returns_an_argument_for_a_lifetime_of_the_impl() {
    assert_error!(
        r#"
        struct Holder<'a> {
            value: &'a u32,
        }

        impl<'a> Holder<'a> {
            fn replace<'b>(&mut self, other: &'b u32) -> &'a u32 {
                other
            }
        }

        fn main() {
            let mut holder = Holder { value: &1 };
            println!("{}", holder.replace(&2));
        }
        "#,
        @"
    Error: lifetime may not live long enough
       ╭─[ main.rs:7:9 ]
       │
     7 │         other
       │         ──┬──
       │           ╰──── this requires that `'b` must outlive `'a`
    ───╯
    "
    );
}

#[test]
fn argument_stored_behind_a_mutable_reference_for_another_lifetime() {
    assert_error!(
        r#"
        fn store<'a, 'b>(slot: &mut &'a u32, value: &'b u32) {
            *slot = value;
        }

        fn main() {
            let mut slot = &1;
            store(&mut slot, &2);
            println!("{}", slot);
        }
        "#,
        @"
    Error: lifetime may not live long enough
       ╭─[ main.rs:2:5 ]
       │
     2 │     *slot = value;
       │     ──────┬──────
       │           ╰──────── this requires that `'b` must outlive `'a`
    ───╯
    "
    );
}

#[test]
fn argument_passed_on_as_static() {
    assert_error!(
        r#"
        fn keep(_value: &'static u32) {}

        fn pass<'a>(value: &'a u32) {
            keep(value);
        }

        fn main() {
            pass(&1);
        }
        "#,
        @"
    Error: borrowed data escapes outside of function
       ╭─[ main.rs:4:5 ]
       │
     4 │     keep(value);
       │     ─────┬─────
       │          ╰─────── argument requires that `'a` must outlive `'static`
    ───╯
    "
    );
}

#[test]
fn argument_bound_to_a_variable_declared_static() {
    assert_error!(
        r#"
        fn bind<'a>(value: &'a u32) {
            let kept: &'static u32 = value;
            println!("{}", kept);
        }

        fn main() {
            bind(&1);
        }
        "#,
        @"
    Error: lifetime may not live long enough
       ╭─[ main.rs:2:30 ]
       │
     2 │     let kept: &'static u32 = value;
       │                              ──┬──
       │                                ╰──── this requires that `'a` must outlive `'static`
    ───╯
    "
    );
}

#[test]
fn local_borrowed_for_a_variable_declared_static() {
    assert_error!(
        r#"
        fn main() {
            let x = 1;
            let kept: &'static u32 = &x;
            println!("{}", kept);
        }
        "#,
        @"
    Error: `x` does not live long enough
       ╭─[ main.rs:3:30 ]
       │
     3 │     let kept: &'static u32 = &x;
       │                              ─┬
       │                               ╰── borrowed value does not live long enough
       │
     5 │ }
       │ ┬
       │ ╰── `x` dropped here while still borrowed
    ───╯
    "
    );
}

#[test]
fn local_borrowed_for_a_variable_declared_with_a_lifetime_of_the_signature() {
    assert_error!(
        r#"
        fn bind<'a>(value: &'a u32) -> u32 {
            let x = 1;
            let mut kept: &'a u32 = value;
            if *kept == 0 {
                kept = &x;
            }
            *kept
        }

        fn main() {
            println!("{}", bind(&1));
        }
        "#,
        @"
    Error: `x` does not live long enough
       ╭─[ main.rs:5:16 ]
       │
     5 │         kept = &x;
       │                ─┬
       │                 ╰── borrowed value does not live long enough
       │
     8 │ }
       │ ┬
       │ ╰── `x` dropped here while still borrowed
    ───╯
    "
    );
}

#[test]
fn lifetimes_that_are_declared_or_implied_to_outlive() {
    assert_output(
        r#"
        struct Pair<'a, 'b: 'a> {
            short: &'a u32,
            long: &'b u32,
        }

        struct Nested<'a, 'b> {
            value: &'a &'b u32,
        }

        struct Holder<'a> {
            value: &'a u32,
        }

        impl<'a> Holder<'a> {
            fn get(&self) -> &'a u32 {
                self.value
            }

            fn borrowed(&self) -> &u32 {
                self.value
            }
        }

        fn declared<'a: 'b, 'b>(x: &'a u32, _y: &'b u32) -> &'b u32 {
            x
        }

        fn declared_in_where<'a, 'b>(x: &'a u32, _y: &'b u32) -> &'b u32
        where
            'a: 'b,
        {
            x
        }

        fn through_another<'a: 'b, 'b: 'c, 'c>(x: &'a u32, _y: &'c u32) -> &'c u32 {
            x
        }

        fn implied_by_reference<'a, 'b>(_x: &'a &'b u32, y: &'b u32) -> &'a u32 {
            y
        }

        fn implied_by_struct<'a, 'b>(pair: Pair<'a, 'b>) -> &'a u32 {
            if *pair.short > 5 {
                pair.short
            } else {
                pair.long
            }
        }

        fn implied_by_field<'a, 'b>(_nested: Nested<'a, 'b>, y: &'b u32) -> &'a u32 {
            y
        }

        static SEVEN: u32 = 7;

        fn from_static<'a>() -> &'a u32 {
            let kept: &'static u32 = &SEVEN;
            kept
        }

        fn annotated<'a>(value: &'a u32) -> &'a u32 {
            let kept: &'a u32 = value;
            kept
        }

        fn main() {
            let (one, two) = (1, 2);
            let holder = Holder { value: &one };
            println!("{} {}", holder.get(), holder.borrowed());
            println!("{} {}", declared(&one, &two), declared_in_where(&one, &two));
            println!("{}", through_another(&one, &two));
            println!("{}", implied_by_reference(&&one, &two));
            println!(
                "{}",
                implied_by_struct(Pair {
                    short: &one,
                    long: &two
                })
            );
            println!("{}", implied_by_field(Nested { value: &&one }, &two));
            println!("{} {}", from_static(), annotated(&one));
        }
        "#,
        "
        1 1
        1 1
        1
        2
        2
        2
        7 1
        ",
    );
}

#[test]
fn argument_cast_to_static() {
    assert_error!(
        r#"
        fn keep<'a>(value: &'a u32) -> u32 {
            let kept = value as &'static u32;
            *kept
        }

        fn main() {
            println!("{}", keep(&1));
        }
        "#,
        @"
    Error: lifetime may not live long enough
       ╭─[ main.rs:2:16 ]
       │
     2 │     let kept = value as &'static u32;
       │                ──────────┬──────────
       │                          ╰──────────── this requires that `'a` must outlive `'static`
    ───╯
    "
    );
}

#[test]
fn local_borrowed_for_a_cast_to_a_lifetime_of_the_signature() {
    assert_error!(
        r#"
        fn keep<'a>(value: &'a u32) -> u32 {
            let x = 2u32;
            let kept = &x as &'a u32;
            *kept + *value
        }

        fn main() {
            println!("{}", keep(&1));
        }
        "#,
        @"
    Error: `x` does not live long enough
       ╭─[ main.rs:3:16 ]
       │
     3 │     let kept = &x as &'a u32;
       │                ─┬
       │                 ╰── borrowed value does not live long enough
       │
     5 │ }
       │ ┬
       │ ╰── `x` dropped here while still borrowed
    ───╯
    "
    );
}

#[test]
fn argument_passed_for_a_type_argument_written_as_static() {
    assert_error!(
        r#"
        fn same<T>(value: T) -> T {
            value
        }

        fn keep<'a>(value: &'a u32) -> u32 {
            *same::<&'static u32>(value)
        }

        fn main() {
            println!("{}", keep(&1));
        }
        "#,
        @"
    Error: borrowed data escapes outside of function
       ╭─[ main.rs:6:6 ]
       │
     6 │     *same::<&'static u32>(value)
       │      ─────────────┬─────────────
       │                   ╰─────────────── argument requires that `'a` must outlive `'static`
    ───╯
    "
    );
}

#[test]
fn argument_passed_for_a_type_argument_of_the_type_written_as_static() {
    assert_error!(
        r#"
        struct Holder<T>(T);

        impl<T> Holder<T> {
            fn new(value: T) -> Self {
                Holder(value)
            }
        }

        fn keep<'a>(value: &'a u32) -> u32 {
            *Holder::<&'static u32>::new(value).0
        }

        fn main() {
            println!("{}", keep(&1));
        }
        "#,
        @"
    Error: borrowed data escapes outside of function
        ╭─[ main.rs:10:6 ]
        │
     10 │     *Holder::<&'static u32>::new(value).0
        │      ─────────────────┬────────────────
        │                       ╰────────────────── argument requires that `'a` must outlive `'static`
    ────╯
    "
    );
}

#[test]
fn argument_passed_for_a_type_argument_of_a_method_written_as_static() {
    assert_error!(
        r#"
        struct Maker;

        impl Maker {
            fn same<T>(&self, value: T) -> T {
                value
            }
        }

        fn keep<'a>(value: &'a u32) -> u32 {
            *Maker.same::<&'static u32>(value)
        }

        fn main() {
            println!("{}", keep(&1));
        }
        "#,
        @"
    Error: borrowed data escapes outside of function
        ╭─[ main.rs:10:6 ]
        │
     10 │     *Maker.same::<&'static u32>(value)
        │      ────────────────┬────────────────
        │                      ╰────────────────── argument requires that `'a` must outlive `'static`
    ────╯
    "
    );
}

#[test]
fn local_borrowed_for_a_type_argument_written_with_a_lifetime_of_the_signature() {
    assert_error!(
        r#"
        fn same<T>(value: T) -> T {
            value
        }

        fn keep<'a>(value: &'a u32) -> u32 {
            let x = 2;
            *same::<&'a u32>(&x) + *value
        }

        fn main() {
            println!("{}", keep(&1));
        }
        "#,
        @"
    Error: `x` does not live long enough
       ╭─[ main.rs:7:22 ]
       │
     7 │     *same::<&'a u32>(&x) + *value
       │                      ─┬
       │                       ╰── borrowed value does not live long enough
     8 │ }
       │ ┬
       │ ╰── `x` dropped here while still borrowed
    ───╯
    "
    );
}

#[test]
fn closure_argument_written_with_a_lifetime_is_kept_as_static() {
    assert_error!(
        r#"
        fn keep<'a>(value: &'a u32) -> u32 {
            let read = |seen: &'a u32| {
                let kept: &'static u32 = seen;
                *kept
            };
            read(value)
        }

        fn main() {
            println!("{}", keep(&1));
        }
        "#,
        @"
    Error: lifetime may not live long enough
       ╭─[ main.rs:3:34 ]
       │
     3 │         let kept: &'static u32 = seen;
       │                                  ──┬─
       │                                    ╰─── this requires that `'a` must outlive `'static`
    ───╯
    "
    );
}

#[test]
fn closure_returns_its_argument_as_static() {
    assert_error!(
        r#"
        fn keep<'a>(value: &'a u32) -> u32 {
            let read = |seen: &'a u32| -> &'static u32 { seen };
            *read(value)
        }

        fn main() {
            println!("{}", keep(&1));
        }
        "#,
        @"
    Error: lifetime may not live long enough
       ╭─[ main.rs:2:50 ]
       │
     2 │     let read = |seen: &'a u32| -> &'static u32 { seen };
       │                                                  ──┬─
       │                                                    ╰─── this requires that `'a` must outlive `'static`
    ───╯
    "
    );
}

#[test]
fn lifetimes_written_in_a_body_that_hold() {
    assert_output(
        r#"
        extern crate alloc;

        use alloc::vec::Vec;

        static SEVEN: u32 = 7;

        fn same<T>(value: T) -> T {
            value
        }

        trait Count {
            fn count(self) -> usize;
        }

        impl Count for &str {
            fn count(self) -> usize {
                self.len()
            }
        }

        fn names() -> Vec<&'static str> {
            let mut names = Vec::new();
            names.push("one");
            names
        }

        fn longest<'a>(first: &'a str, second: &'a str) -> &'a str {
            if first.len() >= second.len() {
                return first;
            }
            let local = alloc::string::String::from("local");
            // The lifetime of the signature is not the one a call of the same function
            // from inside it uses.
            let _ = longest(second, &local).count();
            second
        }

        fn keep<'a>(value: &'a u32) -> u32 {
            let x = 2;
            // A variable that takes its value from a cast to `'static` is not `'static`.
            let mut kept = &SEVEN as &'static u32;
            let mut total = *kept;
            kept = &x;
            total += *kept;
            // Neither is one that takes it from a call with a type argument.
            let mut passed = same::<&'static u32>(&SEVEN);
            total += *passed;
            passed = &x;
            total += *passed;
            total += *same::<&'a u32>(value) + *(value as &'a u32);
            total += *<&'a u32 as Clone>::clone(&value) - 1;
            let mut all = Vec::<&'static u32>::new();
            all.push(value);
            let read = |seen: &'a u32| -> &'a u32 { seen };
            total += *read(value) + all.len() as u32;
            // A type argument that is worked out from a `'static` value takes a shorter
            // borrow as well.
            let local = alloc::string::String::from("one");
            if names().contains(&local.as_str()) {
                total += 100;
            }
            total
        }

        fn main() {
            println!("{}", keep(&1));
            println!("{}", longest("first", "second"));
        }
        "#,
        "
        122
        second
        ",
    );
}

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

#[test]
fn item_of_an_iterator_keeps_the_collection_borrowed() {
    assert_error!(
        r#"
        extern crate alloc;

        use alloc::vec::Vec;

        fn main() {
            let mut values = Vec::new();
            values.push(1);
            let first = values.iter().next();
            values.push(2);
            println!("{}", first.unwrap());
        }
        "#,
        @r#"
    Error: cannot borrow `values` as mutable because it is also borrowed as immutable
        ╭─[ main.rs:9:5 ]
        │
      9 │     values.push(2);
        │     ───┬──
        │        ╰──── mutable borrow occurs here
        │
        ├─[ main.rs:9:5 ]
        │
      8 │     let first = values.iter().next();
        │                 ───┬──
        │                    ╰──── immutable borrow occurs here
        │
     10 │     println!("{}", first.unwrap());
        │                    ──┬──
        │                      ╰──── immutable borrow later used here
    ────╯
    "#
    );
}

#[test]
fn indexed_element_keeps_the_collection_borrowed() {
    assert_error!(
        r#"
        extern crate alloc;

        use alloc::vec::Vec;

        fn main() {
            let mut values = Vec::new();
            values.push(1);
            let first = &values[0];
            values.push(2);
            println!("{}", first);
        }
        "#,
        @r#"
    Error: cannot borrow `values` as mutable because it is also borrowed as immutable
        ╭─[ main.rs:9:5 ]
        │
      9 │     values.push(2);
        │     ───┬──
        │        ╰──── mutable borrow occurs here
        │
        ├─[ main.rs:9:5 ]
        │
      8 │     let first = &values[0];
        │                  ───┬──
        │                     ╰──── immutable borrow occurs here
        │
     10 │     println!("{}", first);
        │     ───┬───
        │        ╰───── immutable borrow later used here
    ────╯
    "#
    );
}

#[test]
fn field_of_an_associated_type_keeps_what_it_borrows() {
    assert_error!(
        r#"
        extern crate alloc;

        use alloc::vec::Vec;

        struct Holder<I: Iterator> {
            item: Option<I::Item>,
            rest: I,
        }

        fn hold<I: Iterator>(mut rest: I) -> Holder<I> {
            let item = rest.next();
            Holder { item, rest }
        }

        fn main() {
            let mut values = Vec::new();
            values.push(1);
            let holder = hold(values.iter());
            let item = holder.item;
            values.push(3);
            println!("{} {}", item.unwrap(), holder.rest.count());
        }
        "#,
        @r#"
    Error: cannot borrow `values` as mutable because it is also borrowed as immutable
        ╭─[ main.rs:20:5 ]
        │
     20 │     values.push(3);
        │     ───┬──
        │        ╰──── mutable borrow occurs here
        │
        ├─[ main.rs:20:5 ]
        │
     18 │     let holder = hold(values.iter());
        │                       ───┬──
        │                          ╰──── immutable borrow occurs here
        │
     21 │     println!("{} {}", item.unwrap(), holder.rest.count());
        │                       ──┬─
        │                         ╰─── immutable borrow later used here
    ────╯
    "#
    );
}

#[test]
fn item_named_by_a_bound_returned_as_static() {
    assert_error!(
        r#"
        fn first<'a, I: Iterator<Item = &'a u32>>(mut items: I) -> &'static u32 {
            items.next().unwrap()
        }

        fn main() {
            let values = [1, 2];
            println!("{}", first(values.iter()));
        }
        "#,
        @"
    Error: lifetime may not live long enough
       ╭─[ main.rs:2:5 ]
       │
     2 │     items.next().unwrap()
       │     ──────────┬──────────
       │               ╰──────────── this requires that `'a` must outlive `'static`
    ───╯
    "
    );
}

#[test]
fn associated_types_that_carry_a_borrow() {
    assert_output(
        r#"
        extern crate alloc;

        use alloc::vec::Vec;

        struct Holder<I: Iterator> {
            item: Option<I::Item>,
            rest: I,
        }

        fn hold<I: Iterator>(mut rest: I) -> Holder<I> {
            let item = rest.next();
            Holder { item, rest }
        }

        fn first<'a, I: Iterator<Item = &'a u32>>(mut items: I) -> &'a u32 {
            items.next().unwrap()
        }

        fn total<'a, I: IntoIterator<Item = &'a u32>>(items: I) -> u32 {
            let mut total = 0;
            for item in items {
                total += *item;
            }
            total
        }

        fn main() {
            let mut values = Vec::new();
            values.push(1);
            values.push(2);
            let one = *values.iter().next().unwrap();
            let two = values[1];
            values.push(one + two);
            println!("{} {}", first(values.iter()), total(&values));
            let holder = hold(values.iter());
            let item = holder.item;
            println!("{} {}", item.unwrap(), holder.rest.count());
            values[0] = 4;
            println!("{}", values[0]);
        }
        "#,
        "
        1 6
        1 2
        4
        ",
    );
}

#[test]
fn declared_bound_of_a_callee_keeps_the_argument_borrowed() {
    assert_error!(
        r#"
        fn longer<'a, 'b>(x: &'a u32, y: &'b u32) -> &'b u32
        where
            'a: 'b,
        {
            if *y > 0 { x } else { y }
        }

        fn main() {
            let b = 1;
            let r;
            {
                let a = 2;
                r = longer(&a, &b);
            }
            println!("{r}");
        }
        "#,
        @r#"
    Error: `a` does not live long enough
        ╭─[ main.rs:13:20 ]
        │
     13 │         r = longer(&a, &b);
        │                    ─┬
        │                     ╰── borrowed value does not live long enough
     14 │     }
        │     ┬
        │     ╰── `a` dropped here while still borrowed
     15 │     println!("{r}");
        │     ───┬───
        │        ╰───── borrow later used here
    ────╯
    "#
    );
}

#[test]
fn argument_of_a_type_that_has_to_be_static() {
    assert_error!(
        r#"
        fn forever<T: 'static>(value: T) -> T {
            value
        }

        fn main() {
            let local = 1;
            let r = forever(&local);
            println!("{r}");
        }
        "#,
        @"
    Error: `local` does not live long enough
       ╭─[ main.rs:7:21 ]
       │
     7 │     let r = forever(&local);
       │                     ───┬──
       │                        ╰──── borrowed value does not live long enough
       │
     9 │ }
       │ ┬
       │ ╰── `local` dropped here while still borrowed
    ───╯
    "
    );
}

#[test]
fn implied_bound_of_a_callee_keeps_the_argument_borrowed() {
    assert_error!(
        r#"
        fn shorten<'a, 'b>(_witness: &'a &'b (), value: &'b u32) -> &'a u32 {
            value
        }

        fn main() {
            let unit = ();
            let witness = &unit;
            let r;
            {
                let local = 1;
                r = shorten(&witness, &local);
            }
            println!("{r}");
        }
        "#,
        @r#"
    Error: `local` does not live long enough
        ╭─[ main.rs:11:31 ]
        │
     11 │         r = shorten(&witness, &local);
        │                               ───┬──
        │                                  ╰──── borrowed value does not live long enough
     12 │     }
        │     ┬
        │     ╰── `local` dropped here while still borrowed
     13 │     println!("{r}");
        │     ───┬───
        │        ╰───── borrow later used here
    ────╯
    "#
    );
}

#[test]
fn result_of_a_trait_object_method_keeps_the_receiver_borrowed() {
    assert_error!(
        r#"
        trait Named {
            fn name(&self) -> &u32;
        }

        struct One(u32);

        impl Named for One {
            fn name(&self) -> &u32 {
                &self.0
            }
        }

        fn main() {
            let mut one = One(1);
            let named: &dyn Named = &one;
            let name = named.name();
            one.0 = 2;
            println!("{name}");
        }
        "#,
        @r#"
    Error: cannot assign to `one.0` because it is borrowed
        ╭─[ main.rs:17:5 ]
        │
     17 │     one.0 = 2;
        │     ────┬────
        │         ╰────── `one.0` is assigned to here but it was already borrowed
        │
        ├─[ main.rs:17:5 ]
        │
     15 │     let named: &dyn Named = &one;
        │                             ──┬─
        │                               ╰─── `one` is borrowed here
        │
     18 │     println!("{name}");
        │     ───┬───
        │        ╰───── borrow later used here
    ────╯
    "#
    );
}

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

#[test]
fn calls_that_satisfy_lifetime_bounds() {
    assert_output(
        r#"
        extern crate alloc;

        use alloc::vec::Vec;

        fn longer<'a, 'b>(x: &'a u32, y: &'b u32) -> &'b u32
        where
            'a: 'b,
        {
            if *y > 0 { x } else { y }
        }

        fn forever<T: 'static>(value: T) -> T {
            value
        }

        trait Named {
            fn name(&self) -> &u32;
            fn rename(&mut self, name: u32);
        }

        struct One(u32);

        impl Named for One {
            fn name(&self) -> &u32 {
                &self.0
            }

            fn rename(&mut self, name: u32) {
                self.0 = name;
            }
        }

        fn same(x: &u32) -> &u32 {
            x
        }

        fn bump(x: &mut u32) {
            *x += 1;
        }

        fn add<'a>(values: &mut Vec<&'a u32>, value: &'a u32) {
            values.push(value);
        }

        struct Table {
            bump: fn(&mut u32),
            same: fn(&u32) -> &u32,
        }

        fn apply<F: Fn(&u32) -> &u32>(f: F, x: &u32) -> u32 {
            let local = 1;
            *f(&local) + *f(x)
        }

        fn call<'a>(f: fn(&'a u32) -> &'a u32, x: &'a u32) -> &'a u32 {
            f(x)
        }

        fn main() {
            let a = 2;
            let r;
            {
                let b = 1;
                r = *longer(&a, &b);
            }
            static FOREVER: u32 = 3;
            println!("{r} {}", forever(&FOREVER));

            let mut one = One(4);
            let named: &mut dyn Named = &mut one;
            let name = *named.name();
            named.rename(name + 1);
            println!("{}", named.name());

            let mut count = 0;
            let f: fn(&mut u32) = bump;
            f(&mut count);
            f(&mut count);
            let g = same;
            let first = *g(&count);
            count += 1;
            println!("{first} {}", g(&count));

            let table = Table { bump, same };
            (table.bump)(&mut count);
            let seen = (table.same)(&count);
            println!("{seen}");
            (table.bump)(&mut count);

            let mut values = Vec::new();
            let h = add;
            h(&mut values, &a);
            h(&mut values, &count);
            println!("{}", values.len());

            println!("{} {}", apply(same, &a), call(same, &a));
            let wrap: fn(u32) -> Option<u32> = Some;
            println!("{}", wrap(a).unwrap());
        }
        "#,
        "
        2 3
        5
        2 3
        4
        2
        3 2
        2
        ",
    );
}

#[test]
fn closure_returns_a_reference_to_its_local() {
    assert_error!(
        r#"
        fn main() {
            let pick = |x: u32| -> &u32 {
                let local = x;
                &local
            };
            println!("{}", pick(1));
        }
        "#,
        @"
    Error: cannot return reference to local variable `local`
       ╭─[ main.rs:4:9 ]
       │
     4 │         &local
       │         ───┬──
       │            ╰──── returns a reference to data owned by the current function
    ───╯
    "
    );
}

#[test]
fn result_of_a_closure_keeps_the_argument_borrowed() {
    assert_error!(
        r#"
        fn main() {
            let same = |x| x;
            let r: &u32;
            {
                let local = 1;
                r = same(&local);
            }
            println!("{r}");
        }
        "#,
        @r#"
    Error: `local` does not live long enough
       ╭─[ main.rs:6:18 ]
       │
     6 │         r = same(&local);
       │                  ───┬──
       │                     ╰──── borrowed value does not live long enough
     7 │     }
       │     ┬
       │     ╰── `local` dropped here while still borrowed
     8 │     println!("{r}");
       │     ───┬───
       │        ╰───── borrow later used here
    ───╯
    "#
    );
}

#[test]
fn closure_keeps_its_argument_in_what_it_captures() {
    assert_error!(
        r#"
        extern crate alloc;

        use alloc::vec::Vec;

        fn main() {
            let mut seen: Vec<&u32> = Vec::new();
            let mut keep = |x| seen.push(x);
            {
                let local = 1;
                keep(&local);
            }
            println!("{}", seen.len());
        }
        "#,
        @r#"
    Error: `local` does not live long enough
        ╭─[ main.rs:10:14 ]
        │
     10 │         keep(&local);
        │              ───┬──
        │                 ╰──── borrowed value does not live long enough
     11 │     }
        │     ┬
        │     ╰── `local` dropped here while still borrowed
     12 │     println!("{}", seen.len());
        │                    ──┬─
        │                      ╰─── borrow later used here
    ────╯
    "#
    );
}

#[test]
fn result_of_a_closure_keeps_what_it_captures_borrowed() {
    assert_error!(
        r#"
        fn main() {
            let mut value = 1;
            let r = {
                let borrowed = &value;
                let get = move || borrowed;
                get()
            };
            value = 2;
            println!("{r} {value}");
        }
        "#,
        @r#"
    Error: cannot assign to `value` because it is borrowed
       ╭─[ main.rs:8:5 ]
       │
     8 │     value = 2;
       │     ────┬────
       │         ╰────── `value` is assigned to here but it was already borrowed
       │
       ├─[ main.rs:8:5 ]
       │
     4 │         let borrowed = &value;
       │                        ───┬──
       │                           ╰──── `value` is borrowed here
       │
     9 │     println!("{r} {value}");
       │     ───┬───
       │        ╰───── borrow later used here
    ───╯
    "#
    );
}

#[test]
fn closure_given_to_a_function_keeps_the_items_it_is_called_with() {
    assert_error!(
        r#"
        extern crate alloc;

        use alloc::vec::Vec;

        fn main() {
            let mut seen: Vec<&u32> = Vec::new();
            {
                let values = [1, 2];
                values.iter().for_each(|x| seen.push(x));
            }
            println!("{}", seen.len());
        }
        "#,
        @r#"
    Error: `values` does not live long enough
        ╭─[ main.rs:9:9 ]
        │
      9 │         values.iter().for_each(|x| seen.push(x));
        │         ───┬──
        │            ╰──── borrowed value does not live long enough
     10 │     }
        │     ┬
        │     ╰── `values` dropped here while still borrowed
     11 │     println!("{}", seen.len());
        │                    ──┬─
        │                      ╰─── borrow later used here
    ────╯
    "#
    );
}

#[test]
fn closure_that_keeps_an_argument_given_as_one_that_takes_any_lifetime() {
    assert_error!(
        r#"
        extern crate alloc;

        use alloc::vec::Vec;

        fn call<F: FnMut(&u32)>(mut f: F) {
            let local = 1;
            f(&local);
        }

        fn main() {
            let mut seen: Vec<&u32> = Vec::new();
            call(|x| seen.push(x));
            println!("{}", seen.len());
        }
        "#,
        @"
    Error: borrowed data escapes outside of closure
        ╭─[ main.rs:12:5 ]
        │
     12 │     call(|x| seen.push(x));
        │     ───────────┬──────────
        │                ╰──────────── an argument of the closure is kept after the closure returns
    ────╯
    "
    );
}

#[test]
fn result_of_a_function_that_calls_a_closure_keeps_what_it_captures_borrowed() {
    assert_error!(
        r#"
        fn call<R, F: FnOnce() -> R>(f: F) -> R {
            f()
        }

        fn main() {
            let mut value = 1;
            let r = call(|| &value);
            value = 2;
            println!("{r} {value}");
        }
        "#,
        @r#"
    Error: cannot assign to `value` because it is borrowed
       ╭─[ main.rs:8:5 ]
       │
     8 │     value = 2;
       │     ────┬────
       │         ╰────── `value` is assigned to here but it was already borrowed
       │
       ├─[ main.rs:8:5 ]
       │
     7 │     let r = call(|| &value);
       │                  ────┬────
       │                      ╰────── `value` is borrowed here
       │
     9 │     println!("{r} {value}");
       │     ───┬───
       │        ╰───── borrow later used here
    ───╯
    "#
    );
}

#[test]
fn mapped_iterator_keeps_the_collection_borrowed() {
    assert_error!(
        r#"
        extern crate alloc;

        use alloc::vec::Vec;

        fn main() {
            let mut values = Vec::new();
            values.push(1);
            let mut mapped = values.iter().map(|x| x);
            let first = mapped.next();
            values.push(2);
            println!("{}", first.unwrap());
        }
        "#,
        @r#"
    Error: cannot borrow `values` as mutable because it is also borrowed as immutable
        ╭─[ main.rs:10:5 ]
        │
     10 │     values.push(2);
        │     ───┬──
        │        ╰──── mutable borrow occurs here
        │
        ├─[ main.rs:10:5 ]
        │
      8 │     let mut mapped = values.iter().map(|x| x);
        │                      ───┬──
        │                         ╰──── immutable borrow occurs here
        │
     11 │     println!("{}", first.unwrap());
        │                    ──┬──
        │                      ╰──── immutable borrow later used here
    ────╯
    "#
    );
}

#[test]
fn closures_that_keep_what_they_need() {
    assert_output(
        r#"
        extern crate alloc;

        use alloc::vec::Vec;

        fn call<F: Fn(&u32) -> u32>(f: F) -> u32 {
            let local = 1;
            f(&local)
        }

        fn produce<R, F: FnOnce() -> R>(f: F) -> R {
            f()
        }

        fn main() {
            let read = |x: &u32| *x;
            let mut count = 0;
            let first = read(&count);
            count += 1;
            println!("{first} {}", read(&count));

            let mut bump = |x: &mut u32| *x += 1;
            bump(&mut count);
            bump(&mut count);
            println!("{count}");

            let base = 10;
            for step in 0..2 {
                let local = step;
                let add = |x: &u32| *x + base;
                println!("{}", add(&local));
            }

            let values = [1, 2];
            let mut seen: Vec<&u32> = Vec::new();
            values.iter().for_each(|x| seen.push(x));
            let mut keep = |x| seen.push(x);
            keep(&count);
            println!("{}", seen.len());

            println!("{}", call(|x| *x + base));
            let borrowed = produce(|| &base);
            println!("{borrowed}");

            let mut total = 0;
            for item in values.iter().map(|x| x) {
                total += *item;
            }
            println!("{total}");

            let outer = |x: &u32| {
                let inner = |y: &u32| *y + *x;
                inner(&base)
            };
            println!("{}", outer(&count));
        }
        "#,
        "
        0 1
        3
        10
        11
        3
        11
        10
        3
        13
        ",
    );
}

#[test]
fn trait_object_behind_a_reference_keeps_what_the_value_borrows() {
    assert_error!(
        r#"
        trait Named {
            fn name(&self) -> u32;
        }

        struct Holder<'a>(&'a u32);

        impl Named for Holder<'_> {
            fn name(&self) -> u32 {
                *self.0
            }
        }

        fn main() {
            let mut value = 1;
            let holder = Holder(&value);
            let named: &dyn Named = &holder;
            value = 2;
            println!("{} {value}", named.name());
        }
        "#,
        @r#"
    Error: cannot assign to `value` because it is borrowed
        ╭─[ main.rs:17:5 ]
        │
     17 │     value = 2;
        │     ────┬────
        │         ╰────── `value` is assigned to here but it was already borrowed
        │
        ├─[ main.rs:17:5 ]
        │
     15 │     let holder = Holder(&value);
        │                         ───┬──
        │                            ╰──── `value` is borrowed here
        │
     18 │     println!("{} {value}", named.name());
        │                            ──┬──
        │                              ╰──── borrow later used here
    ────╯
    "#
    );
}

#[test]
fn trait_object_that_is_said_to_be_static() {
    assert_error!(
        r#"
        trait Named {
            fn name(&self) -> u32;
        }

        struct Holder<'a>(&'a u32);

        impl Named for Holder<'_> {
            fn name(&self) -> u32 {
                *self.0
            }
        }

        fn forever<'a, 'b>(holder: &'a Holder<'b>) -> &'a (dyn Named + 'static) {
            holder
        }

        fn main() {
            let value = 1;
            println!("{}", forever(&Holder(&value)).name());
        }
        "#,
        @"
    Error: lifetime may not live long enough
        ╭─[ main.rs:14:5 ]
        │
     14 │     holder
        │     ───┬──
        │        ╰──── this requires that `'b` must outlive `'static`
    ────╯
    "
    );
}

#[test]
fn trait_object_returned_for_longer_than_it_is_said_to_live() {
    assert_error!(
        r#"
        trait Named {
            fn name(&self) -> &u32;
        }

        struct Holder<'a>(&'a u32);

        impl Named for Holder<'_> {
            fn name(&self) -> &u32 {
                self.0
            }
        }

        fn name<'a, 'b>(named: &'a (dyn Named + 'b)) -> &'b u32 {
            named.name()
        }

        fn main() {
            let value = 1;
            println!("{}", name(&Holder(&value)));
        }
        "#,
        @"
    Error: lifetime may not live long enough
        ╭─[ main.rs:14:5 ]
        │
     14 │     named.name()
        │     ──────┬─────
        │           ╰─────── this requires that `'a` must outlive `'b`
    ────╯
    "
    );
}

#[test]
fn trait_object_keeps_what_a_method_is_given_for_its_argument() {
    assert_error!(
        r#"
        extern crate alloc;

        use alloc::vec::Vec;

        trait Sink<T> {
            fn put(&mut self, item: T);
        }

        impl<'a> Sink<&'a u32> for Vec<&'a u32> {
            fn put(&mut self, item: &'a u32) {
                self.push(item);
            }
        }

        fn main() {
            let mut seen: Vec<&u32> = Vec::new();
            {
                let sink: &mut dyn Sink<&u32> = &mut seen;
                let local = 1;
                sink.put(&local);
            }
            println!("{}", seen.len());
        }
        "#,
        @r#"
    Error: `local` does not live long enough
        ╭─[ main.rs:20:18 ]
        │
     20 │         sink.put(&local);
        │                  ───┬──
        │                     ╰──── borrowed value does not live long enough
     21 │     }
        │     ┬
        │     ╰── `local` dropped here while still borrowed
     22 │     println!("{}", seen.len());
        │                    ──┬─
        │                      ╰─── borrow later used here
    ────╯
    "#
    );
}

#[test]
fn trait_objects_that_live_long_enough() {
    assert_output(
        r#"
        extern crate alloc;

        use alloc::vec::Vec;

        trait Named {
            fn name(&self) -> &u32;
        }

        struct Holder<'a>(&'a u32);

        impl Named for Holder<'_> {
            fn name(&self) -> &u32 {
                self.0
            }
        }

        trait Sink<T> {
            fn put(&mut self, item: T);
        }

        impl<'a> Sink<&'a u32> for Vec<&'a u32> {
            fn put(&mut self, item: &'a u32) {
                self.push(item);
            }
        }

        struct Shown<'a> {
            named: &'a dyn Named,
        }

        fn show(named: &dyn Named) -> u32 {
            *named.name()
        }

        fn name<'a, 'b>(named: &'a (dyn Named + 'b)) -> &'a u32 {
            named.name()
        }

        fn feed<'a>(sink: &mut dyn Sink<&'a u32>, item: &'a u32) {
            sink.put(item);
        }

        fn main() {
            let mut value = 1;
            {
                let holder = Holder(&value);
                let named: &dyn Named = &holder;
                let shown = Shown { named };
                println!("{} {} {}", show(&holder), name(named), shown.named.name());
            }
            value += 1;

            let mut seen: Vec<&u32> = Vec::new();
            {
                let sink: &mut dyn Sink<&u32> = &mut seen;
                sink.put(&value);
                feed(sink, &value);
            }
            println!("{}", seen.len());
        }
        "#,
        "
        1 1 1
        2
        ",
    );
}

#[test]
fn method_of_a_trait_with_a_lifetime_parameter_called_on_a_trait_object() {
    assert_output(
        r#"
        trait Source<'a> {
            fn get(&self) -> &'a u32;
        }

        struct Wrapper<'a>(&'a u32);

        impl<'a> Source<'a> for Wrapper<'a> {
            fn get(&self) -> &'a u32 {
                self.0
            }
        }

        fn main() {
            let value = 1;
            let wrapper = Wrapper(&value);
            let source: &dyn Source = &wrapper;
            println!("{}", source.get());
        }
        "#,
        "1",
    );
}

#[test]
fn local_borrowed_for_a_lifetime_argument_of_a_type_alias() {
    assert_error!(
        r#"
        type Ref<'a> = &'a u32;

        fn main() {
            let x = 1;
            let kept: Ref<'static> = &x;
            println!("{}", kept);
        }
        "#,
        @"
    Error: `x` does not live long enough
       ╭─[ main.rs:5:30 ]
       │
     5 │     let kept: Ref<'static> = &x;
       │                              ─┬
       │                               ╰── borrowed value does not live long enough
       │
     7 │ }
       │ ┬
       │ ╰── `x` dropped here while still borrowed
    ───╯
    "
    );
}

#[test]
fn lifetime_arguments_of_a_type_alias_in_a_signature() {
    assert_error!(
        r#"
        type Ref<'a> = &'a u32;

        fn second<'a, 'b>(_x: Ref<'a>, y: Ref<'b>) -> Ref<'a> {
            y
        }

        fn main() {
            println!("{}", second(&1, &2));
        }
        "#,
        @"
    Error: lifetime may not live long enough
       ╭─[ main.rs:4:5 ]
       │
     4 │     y
       │     ┬
       │     ╰── this requires that `'b` must outlive `'a`
    ───╯
    "
    );
}

#[test]
fn lifetime_arguments_of_a_type_alias_are_the_ones_it_is_given() {
    assert_output(
        r#"
        type Pair<'a, 'b> = (&'a u32, &'b u32);

        fn first<'a, 'b>(pair: Pair<'a, 'b>) -> &'a u32 {
            pair.0
        }

        fn main() {
            let x = 1;
            let kept = {
                let y = 2;
                first((&x, &y))
            };
            println!("{}", kept);
        }
        "#,
        "1",
    );
}

#[test]
fn local_borrowed_for_an_argument_whose_impl_trait_is_bound_by_static() {
    assert_error!(
        r#"
        fn keep(_value: impl Copy + 'static) {}

        fn main() {
            let x = 1;
            keep(&x);
        }
        "#,
        @"
    Error: `x` does not live long enough
       ╭─[ main.rs:5:10 ]
       │
     5 │     keep(&x);
       │          ─┬
       │           ╰── borrowed value does not live long enough
     6 │ }
       │ ┬
       │ ╰── `x` dropped here while still borrowed
    ───╯
    "
    );
}

#[test]
fn impl_trait_bound_by_a_lifetime_of_the_signature() {
    assert_output(
        r#"
        fn second<'a>(_value: impl Copy + 'a, other: &'a u32) -> &'a u32 {
            other
        }

        fn main() {
            let x = 1;
            let y = 2;
            println!("{}", second(&x, &y));
        }
        "#,
        "2",
    );
}

#[test]
fn local_borrowed_for_a_type_whose_trait_is_bound_by_static() {
    assert_error!(
        r#"
        trait Forever: 'static {}

        struct Holder<'a>(&'a u32);

        impl Forever for Holder<'static> {}

        fn keep<T: Forever>(_value: T) {}

        fn main() {
            let x = 1;
            keep(Holder(&x));
        }
        "#,
        @"
    Error: `x` does not live long enough
        ╭─[ main.rs:11:17 ]
        │
     11 │     keep(Holder(&x));
        │                 ─┬
        │                  ╰── borrowed value does not live long enough
     12 │ }
        │ ┬
        │ ╰── `x` dropped here while still borrowed
    ────╯
    "
    );
}

#[test]
fn lifetime_bound_on_a_lifetime_parameter_of_a_where_clause() {
    assert_error!(
        r#"
        fn longer<'a, 'b>(x: &'a u32, _y: &'b u32) -> &'b u32
        where
            'b: 'a,
        {
            x
        }

        fn main() {
            println!("{}", longer(&1, &2));
        }
        "#,
        @"
    Error: lifetime may not live long enough
       ╭─[ main.rs:5:5 ]
       │
     5 │     x
       │     ┬
       │     ╰── this requires that `'a` must outlive `'b`
    ───╯
    "
    );
}

#[test]
fn local_borrowed_for_a_lifetime_argument_of_a_function() {
    assert_error!(
        r#"
        fn hold<'a, T: 'a>(value: T) -> T {
            value
        }

        fn main() {
            let x = 1;
            let held = hold::<'static, &u32>(&x);
            println!("{}", held);
        }
        "#,
        @"
    Error: `x` does not live long enough
       ╭─[ main.rs:7:38 ]
       │
     7 │     let held = hold::<'static, &u32>(&x);
       │                                      ─┬
       │                                       ╰── borrowed value does not live long enough
       │
     9 │ }
       │ ┬
       │ ╰── `x` dropped here while still borrowed
    ───╯
    "
    );
}

#[test]
fn local_borrowed_for_the_only_argument_of_a_function_that_is_written() {
    assert_error!(
        r#"
        fn hold<'a, T: 'a>(value: T) -> T {
            value
        }

        fn main() {
            let x = 1;
            let held = hold::<'static>(&x);
            println!("{}", held);
        }
        "#,
        @"
    Error: `x` does not live long enough
       ╭─[ main.rs:7:32 ]
       │
     7 │     let held = hold::<'static>(&x);
       │                                ─┬
       │                                 ╰── borrowed value does not live long enough
       │
     9 │ }
       │ ┬
       │ ╰── `x` dropped here while still borrowed
    ───╯
    "
    );
}

#[test]
fn local_borrowed_for_a_lifetime_argument_of_a_method() {
    assert_error!(
        r#"
        struct Holder;

        impl Holder {
            fn hold<'a, T: 'a>(&self, value: T) -> T {
                value
            }
        }

        fn main() {
            let x = 1;
            let held = Holder.hold::<'static, &u32>(&x);
            println!("{}", held);
        }
        "#,
        @"
    Error: `x` does not live long enough
        ╭─[ main.rs:11:45 ]
        │
     11 │     let held = Holder.hold::<'static, &u32>(&x);
        │                                             ─┬
        │                                              ╰── borrowed value does not live long enough
        │
     13 │ }
        │ ┬
        │ ╰── `x` dropped here while still borrowed
    ────╯
    "
    );
}

#[test]
fn lifetime_argument_of_a_function_that_is_declared_around_the_call() {
    assert_output(
        r#"
        fn hold<'a, T: 'a>(value: T) -> T {
            value
        }

        fn first<'a>(x: &'a u32) -> &'a u32 {
            hold::<'a, &u32>(x)
        }

        fn main() {
            let x = 1;
            println!("{}", first(&x));
        }
        "#,
        "1",
    );
}

#[test]
fn elided_return_lifetime_is_not_the_one_of_an_argument_of_type_self() {
    assert_error!(
        r#"
        struct Wrapper<'a> {
            r: &'a u32,
        }

        impl<'a> Wrapper<'a> {
            fn inner(self, _other: &u32) -> &u32 {
                self.r
            }
        }

        fn main() {
            let x = 1;
            println!("{}", Wrapper { r: &x }.inner(&2));
        }
        "#,
        rustc: "explicit lifetime required in the type of `_other`",
        @"
    Error: lifetime may not live long enough
       ╭─[ main.rs:7:9 ]
       │
     7 │         self.r
       │         ───┬──
       │            ╰──── this requires that `'a` must outlive `'1`
    ───╯
    "
    );
}

#[test]
fn elided_return_lifetime_is_the_one_of_the_only_reference_beside_self() {
    assert_output(
        r#"
        struct Wrapper<'a> {
            r: &'a u32,
        }

        impl<'a> Wrapper<'a> {
            fn other(self, other: &u32) -> &u32 {
                let _ = self.r;
                other
            }
        }

        fn main() {
            let y = 2;
            let kept = {
                let x = 1;
                Wrapper { r: &x }.other(&y)
            };
            println!("{}", kept);
        }
        "#,
        "2",
    );
}

#[test]
fn lifetime_left_out_in_the_type_of_a_static_is_static() {
    assert_output(
        r#"
        struct Wrapper<'a> {
            r: &'a u32,
        }

        static WRAPPER: Wrapper = Wrapper { r: &1 };
        const REFERENCE: &u32 = &2;

        fn from_static() -> &'static u32 {
            WRAPPER.r
        }

        fn from_const() -> &'static u32 {
            REFERENCE
        }

        fn main() {
            println!("{} {}", from_static(), from_const());
        }
        "#,
        "1 2",
    );
}

#[test]
fn type_written_for_a_pattern_is_what_the_value_it_takes_apart_has() {
    assert_error!(
        r#"
        fn first<'a>(pair: (&'a u32, u32)) -> u32 {
            let (kept, _): (&'static u32, u32) = pair;
            *kept
        }

        fn main() {
            println!("{}", first((&1, 2)));
        }
        "#,
        @"
    Error: lifetime may not live long enough
       ╭─[ main.rs:2:20 ]
       │
     2 │     let (kept, _): (&'static u32, u32) = pair;
       │                    ─────────┬─────────
       │                             ╰─────────── this requires that `'a` must outlive `'static`
    ───╯
    "
    );
}

#[test]
fn type_written_for_a_pattern_keeps_a_temporary_borrowed() {
    assert_error!(
        r#"
        fn main() {
            let x = 5;
            let (kept, _): (&'static u32, u32) = (&x, 1);
            println!("{}", kept);
        }
        "#,
        @"
    Error: `x` does not live long enough
       ╭─[ main.rs:3:43 ]
       │
     3 │     let (kept, _): (&'static u32, u32) = (&x, 1);
       │                                           ─┬
       │                                            ╰── borrowed value does not live long enough
       │
     5 │ }
       │ ┬
       │ ╰── `x` dropped here while still borrowed
    ───╯
    "
    );
}

#[test]
fn lifetimes_written_for_a_pattern_and_after_as_that_hold() {
    assert_output(
        r#"
        fn first<'a>(pair: (&'a u32, u32)) -> u32 {
            let (kept, _): (&'a u32, u32) = pair;
            let (other, _): (&u32, u32) = (&7, 1);
            *kept + *other
        }

        fn pick<'a>(value: &'a u32) -> &'a u32 {
            let kept = value as &'a u32;
            kept
        }

        fn main() {
            println!("{}", first((&1, 2)));
            println!("{}", pick(&3));
        }
        "#,
        "
        8
        3
        ",
    );
}

#[test]
fn lifetime_written_for_the_type_a_function_is_named_through_is_kept() {
    assert_error!(
        r#"
        struct Wrapper<'a> {
            r: &'a u32,
        }

        impl<'a> Wrapper<'a> {
            fn new(r: &'a u32) -> Self {
                Wrapper { r }
            }
        }

        fn main() {
            let x = 1;
            let wrapper = Wrapper::<'static>::new(&x);
            println!("{}", wrapper.r);
        }
        "#,
        @"
    Error: `x` does not live long enough
        ╭─[ main.rs:13:43 ]
        │
     13 │     let wrapper = Wrapper::<'static>::new(&x);
        │                                           ─┬
        │                                            ╰── borrowed value does not live long enough
        │
     15 │ }
        │ ┬
        │ ╰── `x` dropped here while still borrowed
    ────╯
    "
    );
}

#[test]
fn function_named_through_self_is_of_the_type_self_is() {
    assert_error!(
        r#"
        struct Wrapper<'a> {
            r: &'a u32,
        }

        impl<'a> Wrapper<'a> {
            fn new(r: &'a u32) -> Self {
                Wrapper { r }
            }

            fn other<'b>(&self, r: &'b u32) -> Wrapper<'b> {
                Self::new(r)
            }
        }

        fn main() {
            let x = 1;
            let y = 2;
            println!("{}", Wrapper::new(&x).other(&y).r);
        }
        "#,
        @"
    Error: lifetime may not live long enough
        ╭─[ main.rs:11:9 ]
        │
     11 │         Self::new(r)
        │         ──────┬─────
        │               ╰─────── this requires that `'a` must outlive `'b`
    ────╯
    "
    );
}

#[test]
fn lifetime_written_for_the_self_type_of_a_trait_method_is_kept() {
    assert_error!(
        r#"
        trait Keep {
            fn keep(self) -> Self;
        }

        impl<'a> Keep for &'a u32 {
            fn keep(self) -> Self {
                self
            }
        }

        fn main() {
            let x = 1;
            let kept = <&'static u32 as Keep>::keep(&x);
            println!("{}", kept);
        }
        "#,
        @"
    Error: `x` does not live long enough
        ╭─[ main.rs:13:45 ]
        │
     13 │     let kept = <&'static u32 as Keep>::keep(&x);
        │                                             ─┬
        │                                              ╰── borrowed value does not live long enough
        │
     15 │ }
        │ ┬
        │ ╰── `x` dropped here while still borrowed
    ────╯
    "
    );
}

#[test]
fn lifetimes_written_where_a_function_is_named_that_hold() {
    assert_output(
        r#"
        extern crate alloc;

        use alloc::vec::Vec;

        struct Wrapper<'a> {
            r: &'a u32,
        }

        impl<'a> Wrapper<'a> {
            fn new(r: &'a u32) -> Self {
                Wrapper { r }
            }

            fn again(&self) -> Self {
                Self::new(self.r)
            }
        }

        trait Keep {
            fn keep(self) -> Self;
        }

        impl<'a> Keep for &'a u32 {
            fn keep(self) -> Self {
                self
            }
        }

        fn first<'a>(value: &'a u32) -> &'a u32 {
            let mut values = Vec::<&'a u32>::new();
            values.push(<&'a u32 as Keep>::keep(value));
            let wrapper = <Wrapper<'a>>::new(values[0]);
            wrapper.again().r
        }

        fn main() {
            let x = 1;
            println!("{}", first(&x));
        }
        "#,
        "1",
    );
}

#[test]
fn methods_of_a_trait_with_a_lifetime_parameter_give_that_lifetime() {
    assert_output(
        r#"
        struct Wrapper<'a> {
            r: &'a u32,
        }

        trait Source<'a> {
            fn get(&self) -> &'a u32;

            fn twice(&self) -> (&'a u32, &'a u32) {
                (self.get(), self.get())
            }
        }

        impl<'a> Source<'a> for Wrapper<'a> {
            fn get(&self) -> &'a u32 {
                self.r
            }
        }

        fn through_bound<'a, T: Source<'a>>(source: &T) -> &'a u32 {
            source.get()
        }

        fn through_object<'a>(source: &dyn Source<'a>) -> &'a u32 {
            source.get()
        }

        fn through_default<'a>(wrapper: &Wrapper<'a>) -> &'a u32 {
            wrapper.twice().1
        }

        fn through_path<'a, T: Source<'a>>(source: &T) -> &'a u32 {
            <T as Source<'a>>::get(source)
        }

        fn main() {
            let x = 1;
            let wrapper = Wrapper { r: &x };
            println!("{}", through_bound(&wrapper));
            println!("{}", through_object(&wrapper));
            println!("{}", through_default(&wrapper));
            println!("{}", through_path(&wrapper));
        }
        "#,
        "
        1
        1
        1
        1
        ",
    );
}

#[test]
fn method_of_a_trait_with_a_lifetime_parameter_called_through_a_bound() {
    assert_error!(
        r#"
        struct Wrapper<'a> {
            r: &'a u32,
        }

        trait Source<'a> {
            fn get(&self) -> &'a u32;
        }

        impl<'a> Source<'a> for Wrapper<'a> {
            fn get(&self) -> &'a u32 {
                self.r
            }
        }

        fn through_bound<'a, T: Source<'a>>(source: &T) -> &'static u32 {
            source.get()
        }

        fn main() {
            println!("{}", through_bound(&Wrapper { r: &1 }));
        }
        "#,
        @"
    Error: lifetime may not live long enough
        ╭─[ main.rs:16:5 ]
        │
     16 │     source.get()
        │     ──────┬─────
        │           ╰─────── this requires that `'a` must outlive `'static`
    ────╯
    "
    );
}

#[test]
fn method_of_a_trait_object_gives_the_lifetime_the_trait_object_says() {
    assert_error!(
        r#"
        struct Wrapper<'a> {
            r: &'a u32,
        }

        trait Source<'a> {
            fn get(&self) -> &'a u32;
        }

        impl<'a> Source<'a> for Wrapper<'a> {
            fn get(&self) -> &'a u32 {
                self.r
            }
        }

        fn through_object<'a>(source: &dyn Source<'a>) -> &'static u32 {
            source.get()
        }

        fn main() {
            println!("{}", through_object(&Wrapper { r: &1 }));
        }
        "#,
        @"
    Error: lifetime may not live long enough
        ╭─[ main.rs:16:5 ]
        │
     16 │     source.get()
        │     ──────┬─────
        │           ╰─────── this requires that `'a` must outlive `'static`
    ────╯
    "
    );
}

#[test]
fn default_method_of_a_trait_with_a_lifetime_parameter_keeps_the_borrow() {
    assert_error!(
        r#"
        struct Wrapper<'a> {
            r: &'a u32,
        }

        trait Source<'a> {
            fn get(&self) -> &'a u32;

            fn again(&self) -> &'a u32 {
                self.get()
            }
        }

        impl<'a> Source<'a> for Wrapper<'a> {
            fn get(&self) -> &'a u32 {
                self.r
            }
        }

        fn main() {
            let kept;
            {
                let x = 1;
                let wrapper = Wrapper { r: &x };
                kept = wrapper.again();
            }
            println!("{}", kept);
        }
        "#,
        @r#"
    Error: `x` does not live long enough
        ╭─[ main.rs:23:36 ]
        │
     23 │         let wrapper = Wrapper { r: &x };
        │                                    ─┬
        │                                     ╰── borrowed value does not live long enough
        │
     25 │     }
        │     ┬
        │     ╰── `x` dropped here while still borrowed
     26 │     println!("{}", kept);
        │     ───┬───
        │        ╰───── borrow later used here
    ────╯
    "#
    );
}

#[test]
fn impl_written_for_static_is_not_for_a_shorter_borrow() {
    assert_error!(
        r#"
        trait Keep {
            type Kept;

            fn keep(self) -> Self::Kept;
        }

        impl Keep for &'static u32 {
            type Kept = &'static u32;

            fn keep(self) -> &'static u32 {
                self
            }
        }

        fn keep_any<T: Keep>(value: T) -> T::Kept {
            value.keep()
        }

        fn main() {
            let kept;
            {
                let x = 1;
                kept = keep_any(&x);
            }
            println!("{}", kept);
        }
        "#,
        @r#"
    Error: `x` does not live long enough
        ╭─[ main.rs:23:25 ]
        │
     23 │         kept = keep_any(&x);
        │                         ─┬
        │                          ╰── borrowed value does not live long enough
     24 │     }
        │     ┬
        │     ╰── `x` dropped here while still borrowed
     25 │     println!("{}", kept);
        │     ───┬───
        │        ╰───── borrow later used here
    ────╯
    "#
    );
}

#[test]
fn impl_written_for_static_is_for_a_static_borrow() {
    assert_output(
        r#"
        trait Keep {
            type Kept;

            fn keep(self) -> Self::Kept;
        }

        impl Keep for &'static u32 {
            type Kept = &'static u32;

            fn keep(self) -> &'static u32 {
                self
            }
        }

        fn keep_any<T: Keep>(value: T) -> T::Kept {
            value.keep()
        }

        static SEVEN: u32 = 7;

        fn main() {
            let kept = keep_any(&SEVEN);
            println!("{}", kept);
        }
        "#,
        "7",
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
