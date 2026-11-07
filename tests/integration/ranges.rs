use crate::{assert_body, assert_error, runner::assert_output};

#[test]
fn range_forms_build_their_structs() {
    assert_output(
        r#"
        fn main() {
            let r = 1u32..4;
            println_old!("{}", r.start);
            println_old!("{}", r.end);
            let from = 5u8..;
            println_old!("{}", from.start);
            let to = ..6i64;
            println_old!("{}", to.end);
            let to_inclusive = ..=7u16;
            println_old!("{}", to_inclusive.end);
            let _full: core::ops::RangeFull = ..;
        }
        "#,
        "
        1
        4
        5
        6
        7
        ",
    );
}

#[test]
fn range_bound_types_are_inferred() {
    assert_output(
        r#"
        fn take(r: core::ops::Range<u64>) -> u64 {
            r.end - r.start
        }

        fn main() {
            let a = 3;
            println_old!("{}", take(a..10));
        }
        "#,
        "
        7
        ",
    );
}

#[test]
fn inclusive_range() {
    assert_output(
        r#"
        fn main() {
            let r = 2u32..=5;
            println_old!("{}", *r.start());
            println_old!("{}", *r.end());
            println_old!("{}", r.is_empty());
            println_old!("{}", (5u32..=2).is_empty());
        }
        "#,
        "
        2
        5
        false
        true
        ",
    );
}

#[test]
fn range_equality() {
    assert_output(
        r#"
        fn main() {
            println_old!("{}", (1u32..4) == (1..4));
            println_old!("{}", (1u32..4) == (1..5));
            println_old!("{}", (1u32..=4) == (1..=4));
            println_old!("{}", (..=4u32) == (..=4));
        }
        "#,
        "
        true
        false
        true
        true
        ",
    );
}

#[test]
fn range_bounds_must_have_one_type() {
    assert_error!(
        r#"
        fn main() {
            let _r = 1u8..2u32;
        }
        "#,
        @"
    Error: type mismatch: expected `u32`, provided `u8`
       ╭─[ main.rs:2:14 ]
       │
     2 │     let _r = 1u8..2u32;
       │              ─┬─
       │               ╰─── type mismatch
    ───╯
    "
    );
}

#[test]
fn range_lowers_to_struct_literal() {
    assert_body!(
        r#"
        fn f(a: u32, b: u32) -> core::ops::RangeInclusive<u32> {
            a..=b
        }

        fn main() {}
        "#,
        "f",
        @"
    fn f(a: u32, b: u32) -> core::ops::range::RangeInclusive<u32> {
        let _return: core::ops::range::RangeInclusive<u32>;
        let _low1: bool;

        {
            _low1 = false;
            _return = core::ops::range::RangeInclusive { start: a, end: b, exhausted: _low1 };
            drop _low1;
        }
        drop b, a;
    }
    "
    );
}
