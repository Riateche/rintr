//! What a closure keeps borrowed: through what it captures, what it is called with, and
//! what it returns.

use crate::{assert_error, runner::assert_output};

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
