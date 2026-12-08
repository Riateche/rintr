//! Borrows kept in structs, enums and collections, and by iterating over them.

use crate::{assert_error, runner::assert_output};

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
