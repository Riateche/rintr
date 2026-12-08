//! Borrows made by matching: what a pattern reads, and what its bindings borrow.

use crate::{assert_error, runner::assert_output};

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
