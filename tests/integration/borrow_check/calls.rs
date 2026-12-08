//! What a call does with the borrows of its arguments, and what its result keeps
//! borrowed.

use crate::{assert_error, runner::assert_output};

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
