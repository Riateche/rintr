//! Default binding modes: a pattern that is not a reference pattern matches a reference by
//! looking through it, and the bindings inside borrow what they match.
//!
//! Reference patterns (`&x`) are here too, since they are what turns that off again.

use crate::{assert_error, runner::assert_output};

#[test]
fn tuple_pattern_matches_reference() {
    assert_output(
        r#"
        fn main() {
            let t = (1, 2u8);
            let (a, b) = &t;
            let a: &i32 = a;
            let b: &u8 = b;
            println!("{} {}", a, b);

            let mut m = (1, 2);
            let (x, y) = &mut m;
            *x += 10;
            *y += 20;
            println!("{} {}", m.0, m.1);
        }
        "#,
        "
        1 2
        11 22
        ",
    );
}

#[test]
fn struct_and_enum_patterns_match_reference() {
    assert_output(
        r#"
        struct P {
            x: i32,
            y: i32,
        }
        struct W(i32, i32);
        enum E {
            A(i32),
            B { v: i32 },
            C,
        }
        fn e(e: &E) -> i32 {
            match e {
                E::A(x) => *x,
                E::B { v } => *v + 100,
                E::C => 7,
            }
        }
        fn bump(p: &mut P) {
            let P { x, y } = p;
            *x += 1;
            *y += 10;
        }
        fn swap(w: &mut W) {
            let W(a, b) = w;
            let t = *a;
            *a = *b;
            *b = t;
        }
        fn main() {
            println!("{} {} {}", e(&E::A(1)), e(&E::B { v: 2 }), e(&E::C));
            let mut p = P { x: 1, y: 2 };
            bump(&mut p);
            println!("{} {}", p.x, p.y);
            let mut w = W(3, 4);
            swap(&mut w);
            println!("{} {}", w.0, w.1);
        }
        "#,
        "
        1 102 7
        2 12
        4 3
        ",
    );
}

#[test]
fn option_behind_reference() {
    assert_output(
        r#"
        fn get(o: &Option<i32>) -> i32 {
            match o {
                Some(x) => *x,
                None => 0,
            }
        }
        fn bump(o: &mut Option<i32>) {
            if let Some(x) = o {
                *x += 1;
            }
        }
        fn or_zero(o: &Option<i32>) -> i32 {
            let Some(x) = o else {
                return 0;
            };
            *x
        }
        fn main() {
            println!("{} {}", get(&Some(5)), get(&None));
            let mut o = Some(1);
            bump(&mut o);
            let mut n = None;
            bump(&mut n);
            println!("{} {}", or_zero(&o), or_zero(&n));
        }
        "#,
        "
        5 0
        2 0
        ",
    );
}

// `Debug` for `Option` is derived, and what the derive expands to matches `self`, a
// reference, against plain patterns.
#[test]
fn derived_debug_matches_self_by_reference() {
    assert_output(
        r#"
        fn main() {
            println!("{:?} {:?}", Some(5), None::<i32>);
        }
        "#,
        "
        Some(5) None
        ",
    );
}

#[test]
fn pattern_positions_match_reference() {
    assert_output(
        r#"
        fn add((a, b): &(i32, i32)) -> i32 {
            *a + *b
        }
        fn main() {
            let pairs: [(i32, i32); 2] = [(1, 2), (3, 4)];
            for (a, b) in pairs.iter() {
                println!("{} {}", a, b);
            }
            println!("{}", add(&pairs[1]));
            let sum = |(a, b): &(i32, i32)| *a + *b;
            println!("{}", sum(&pairs[0]));
        }
        "#,
        "
        1 2
        3 4
        7
        3
        ",
    );
}

// Every reference on the way is looked through, and one shared reference among them makes
// the bindings shared.
#[test]
fn several_references_are_looked_through() {
    assert_output(
        r#"
        fn main() {
            let mut t = (1, 2);
            {
                let (a, b) = &&t;
                let a: &i32 = a;
                let b: &i32 = b;
                println!("{} {}", a, b);
            }
            {
                let mut shared = &t;
                let (a, _) = &mut shared;
                let a: &i32 = a;
                println!("{}", a);
            }
            {
                let unique = &mut t;
                let (_, b) = &unique;
                let b: &i32 = b;
                println!("{}", b);
            }
            {
                let mut unique = &mut t;
                let (a, b) = &mut unique;
                *a += 10;
                *b += 20;
            }
            println!("{} {}", t.0, t.1);
        }
        "#,
        "
        1 2
        1
        2
        11 22
        ",
    );
}

#[test]
fn nested_patterns_behind_reference() {
    assert_output(
        r#"
        struct S {
            pair: (i32, i32),
            flag: Option<bool>,
        }
        fn main() {
            let nested = (1, (2, 3));
            let (a, (b, c)) = &nested;
            let c: &i32 = c;
            println!("{} {} {}", a, b, c);

            // A reference inside what is already being looked through.
            let inner = (2, 3);
            let outer = (1, &inner);
            let (a, (b, c)) = &outer;
            let c: &i32 = c;
            println!("{} {} {}", a, b, c);

            let s = S {
                pair: (4, 5),
                flag: Some(true),
            };
            let S {
                pair: (x, y),
                flag: Some(f),
            } = &s
            else {
                return;
            };
            let f: &bool = f;
            println!("{} {} {}", x, y, f);
        }
        "#,
        "
        1 2 3
        1 2 3
        4 5 true
        ",
    );
}

// `ref` and `mut` say how to bind whatever the default is, and `name @` is a binding like
// any other.
#[test]
fn explicit_binding_modes_behind_reference() {
    assert_output(
        r#"
        fn main() {
            let t = (1, 2, Some(3));
            let &(ref a, mut b, ref c @ Some(_)) = &t else {
                return;
            };
            let a: &i32 = a;
            b += 10;
            let c: &Option<i32> = c;
            println!("{} {} {}", a, b, c.is_some());
            println!("{}", t.1);
        }
        "#,
        "
        1 12 true
        2
        ",
    );
}

#[test]
fn literal_pattern_matches_reference() {
    assert_output(
        r#"
        fn name(n: &u8) -> u32 {
            match n {
                0 => 100,
                1 => 101,
                _ => 199,
            }
        }
        fn both(p: &(u8, bool)) -> u32 {
            match p {
                (1, true) => 1,
                (_, false) => 2,
                _ => 3,
            }
        }
        fn main() {
            println!("{} {} {}", name(&0), name(&1), name(&9));
            println!(
                "{} {} {}",
                both(&(1, true)),
                both(&(1, false)),
                both(&(2, true))
            );
        }
        "#,
        "
        100 101 199
        1 2 3
        ",
    );
}

#[test]
fn slice_pattern_matches_slice_reference() {
    assert_output(
        r#"
        fn describe(s: &[i32]) -> i32 {
            match s {
                [] => 0,
                [x] => *x,
                [first, rest @ ..] => *first * 100 + rest.len() as i32,
            }
        }
        fn bump(s: &mut [i32]) {
            if let [first, .., last] = s {
                *first += 10;
                *last += 20;
            }
            if let [_, rest @ ..] = s {
                rest[0] += 1000;
            }
        }
        fn main() {
            let mut a = [1, 2, 3];
            println!(
                "{} {} {}",
                describe(&a[..0]),
                describe(&a[..1]),
                describe(&a)
            );
            bump(&mut a);
            println!("{} {} {}", a[0], a[1], a[2]);
            let [x, y, z] = &a;
            let z: &i32 = z;
            println!("{} {} {}", x, y, z);
        }
        "#,
        "
        0 1 102
        11 1002 23
        11 1002 23
        ",
    );
}

// These are written in core as `if let [first, ..] = self`.
#[test]
fn slice_end_accessors() {
    assert_output(
        r#"
        fn main() {
            let mut a = [1, 2, 3];
            let empty: [i32; 0] = [];
            println!("{:?} {:?} {:?}", a.first(), a.last(), empty.first());
            if let Some(last) = a.last_mut() {
                *last = 30;
            }
            if let Some(first) = a.first_mut() {
                *first = 10;
            }
            if let Some((first, rest)) = a.split_first() {
                println!("{} {}", first, rest.len());
            }
            if let Some((last, rest)) = a.split_last() {
                println!("{} {}", last, rest.len());
            }
            println!("{}", empty.split_first().is_none());
        }
        "#,
        "
        Some(1) Some(3) None
        10 2
        30 2
        true
        ",
    );
}

// The value's type is only known from the pattern here, so the pattern cannot wait for it
// to find out whether it is a reference.
#[test]
fn pattern_gives_the_value_its_type() {
    assert_output(
        r#"
        fn main() {
            let (a, b) = Default::default();
            let pair: (u8, bool) = (a, b);
            println!("{} {}", pair.0, pair.1);
        }
        "#,
        "
        0 false
        ",
    );
}

#[test]
fn matching_by_reference_does_not_move() {
    assert_output(
        r#"
        struct D(u32);
        impl Drop for D {
            fn drop(&mut self) {
                println!("drop {}", self.0);
            }
        }
        fn main() {
            let pair = (D(1), Some(D(2)));
            let (a, Some(b)) = &pair else {
                return;
            };
            println!("{} {}", a.0, b.0);
            println!("{}", pair.0.0);
        }
        "#,
        "
        1 2
        1
        drop 1
        drop 2
        ",
    );
}

#[test]
fn reference_pattern() {
    assert_output(
        r#"
        fn main() {
            let &x = &5;
            let x: i32 = x;
            let &(a, b) = &(1, 2);
            let mut n = 7;
            let &mut m = &mut n;
            println!("{} {} {} {}", x, a, b, m);

            let values = [1, 2, 3];
            let mut total = 0;
            for &v in values.iter() {
                total += v;
            }
            let double = |&v: &i32| v * 2;
            println!("{} {}", total, double(&values[2]));

            match &Some(4) {
                &Some(v) => println!("{}", v),
                &None => println!("none"),
            }
        }
        "#,
        "
        5 1 2 7
        6 6
        4
        ",
    );
}

// `&` ends matching by reference: what is inside it is bound by value again.
#[test]
fn reference_pattern_behind_reference() {
    assert_output(
        r#"
        fn main() {
            let x = 5;
            let t = (1, &x);
            let &(ref a, &b) = &t;
            let a: &i32 = a;
            let b: i32 = b;
            println!("{} {}", a, b);
        }
        "#,
        "
        1 5
        ",
    );
}

#[test]
fn pattern_does_not_match_referent() {
    assert_error!(
        r#"
        fn main() {
            let x: u32 = 5;
            let (a, b) = &x;
            println!("{} {}", a, b);
        }
        "#,
        rustc: "mismatched types",
        @"
    Error: type mismatch: expected `u32`, provided a tuple pattern
       ╭─[ main.rs:3:9 ]
       │
     3 │     let (a, b) = &x;
       │         ───┬──
       │            ╰──── type mismatch
    ───╯
    "
    );
}
