//! Snapshot tests for the lowering pass, asserting on the Rust-like rendering of the
//! executable representation.
//!
//! These are the review surface for the lowering: each one shows what a source construct
//! becomes once operands are lifted, values have destinations, value-bearing exits are
//! desugared, and drops are explicit.

use crate::assert_body;

#[test]
fn lifts_operands_and_binds_locals() {
    assert_body!(
        r#"
        fn add(a: u32, b: u32) -> u32 {
            let sum = a + b;
            sum
        }

        fn main() {}
        "#,
        "add",
        @"
    fn add(a: u32, b: u32) -> u32 {
        let sum: u32;
        let _return: u32;

        sum = core::ops::arith::{impl}::add(a, b);
        _return = sum;
        drop sum, b, a;
    }
    "
    );
}

#[test]
fn nested_calls_become_one_statement_each() {
    assert_body!(
        r#"
        fn add(a: u32, b: u32) -> u32 {
            a + b
        }

        fn nested(a: u32) -> u32 {
            add(add(a, a), add(a, a))
        }

        fn main() {}
        "#,
        "nested",
        @"
    fn nested(a: u32) -> u32 {
        let _return: u32;
        let _low1: u32;
        let _low2: u32;

        {
            _low1 = crate::add(a, a);
            _low2 = crate::add(a, a);
            _return = crate::add(_low1, _low2);
            drop _low2, _low1;
        }
        drop a;
    }
    "
    );
}

#[test]
fn if_with_a_value_assigns_from_both_branches() {
    assert_body!(
        r#"
        fn pick(c: bool) -> u32 {
            if c { 1u32 } else { 2u32 }
        }

        fn main() {}
        "#,
        "pick",
        @"
    fn pick(c: bool) -> u32 {
        let _return: u32;

        if c {
            _return = 1u32;
        } else {
            _return = 2u32;
        }
        drop c;
    }
    "
    );
}

#[test]
fn loop_with_break_value() {
    assert_body!(
        r#"
        fn first() -> u32 {
            loop {
                break 7u32;
            }
        }

        fn main() {}
        "#,
        "first",
        @"
    fn first() -> u32 {
        let _return: u32;

        loop {
            _return = 7u32;
            break;
        }
    }
    "
    );
}

/// A labeled block keeps a statement of its own -- a `break 'a x` has to land after
/// something -- while an unlabeled block is inlined into its parent.
#[test]
fn labeled_block_with_break_value() {
    assert_body!(
        r#"
        fn first() -> u32 {
            'a: {
                if true {
                    break 'a 7u32;
                }
                9u32
            }
        }

        fn main() {}
        "#,
        "first",
        @"
    fn first() -> u32 {
        let _return: u32;
        let _low1: bool;

        'a: {
            {
                _low1 = true;
                if _low1 {
                    _return = 7u32;
                    break 'a;
                }
                drop _low1;
            }
            _return = 9u32;
        }
    }
    "
    );
}

#[test]
fn early_return_assigns_then_jumps() {
    assert_body!(
        r#"
        fn early(c: bool) -> u32 {
            if c {
                return 1u32;
            }
            2u32
        }

        fn main() {}
        "#,
        "early",
        @"
    fn early(c: bool) -> u32 {
        let _return: u32;

        if c {
            _return = 1u32;
            return;
        }
        _return = 2u32;
        drop c;
    }
    "
    );
}

#[test]
fn while_loop_reevaluates_its_condition() {
    assert_body!(
        r#"
        fn count(mut n: u32) -> u32 {
            while n > 0u32 {
                n = n - 1u32;
            }
            n
        }

        fn main() {}
        "#,
        "count",
        @"
    fn count(n: u32) -> u32 {
        let _return: u32;
        let _low1: &u32;
        let _low2: u32;
        let _low3: &u32;
        let _low4: bool;
        let _low5: u32;
        let _low6: u32;

        loop {
            {
                _low1 = &n;
                _low2 = 0u32;
                _low3 = &_low2;
                _low4 = core::cmp::impls::{impl}::gt(_low1, _low3);
                drop _low3, _low2, _low1;
            }
            if _low4 {
                {
                    _low6 = 1u32;
                    _low5 = core::ops::arith::{impl}::sub(n, _low6);
                    n = _low5;
                    drop _low6, _low5;
                }
            } else {
                break;
            }
            drop _low4;
        }
        _return = n;
        drop n;
    }
    "
    );
}

/// A `for` loop is the iterator protocol written out: `into_iter` once, `next` once per
/// iteration, and a two-armed match whose second arm is what ends the loop. The first arm's
/// pattern is the generated `Some(x)`, which has no source to quote and so renders as
/// `__builtin__`, the same as the arms `?` generates.
#[test]
fn for_loop_desugars_to_loop_and_match() {
    assert_body!(
        r#"
        struct Counter {
            n: u32,
        }

        impl Iterator for Counter {
            type Item = u32;

            fn next(&mut self) -> Option<u32> {
                None
            }
        }

        fn sum(c: Counter) -> u32 {
            let mut total = 0u32;
            for x in c {
                total = total + x;
            }
            total
        }

        fn main() {}
        "#,
        "sum",
        @"
    fn sum(c: crate::Counter) -> u32 {
        let total: u32;
        let x: u32;
        let _return: u32;
        let _low1: crate::Counter;
        let _low2: core::option::Option<u32>;
        let _low3: &mut crate::Counter;
        let _low4: u32;
        flags _low2.0;

        total = 0u32;
        {
            _low1 = core::iter::traits::collect::{impl}::into_iter(c);
            loop {
                {
                    _low3 = &mut _low1;
                    _low2 = crate::{impl}::next(_low3);
                    drop _low3;
                }
                match _low2 {
                    __builtin__ => {
                        {
                            _low4 = core::ops::arith::{impl}::add(total, x);
                            total = _low4;
                            drop _low4;
                        }
                    },
                    _ => {
                        break;
                    },
                }
                drop _low2;
            }
            drop _low1;
        }
        _return = total;
        drop total, c;
    }
    "
    );
}

/// Handing a `&mut` on reborrows it: what the call gets is a fresh borrow of the referent,
/// so the place the reference was read out of remains initialized.
#[test]
fn passing_a_mutable_reference_reborrows_it() {
    assert_body!(
        r#"
        struct S {
            n: u32,
        }

        fn take(r: &mut S) -> u32 {
            r.n
        }

        fn forward(s: &mut S) -> u32 {
            take(s)
        }

        fn main() {}
        "#,
        "forward",
        @"
    fn forward(s: &mut crate::S) -> u32 {
        let _return: u32;
        let _low1: &mut crate::S;

        {
            _low1 = &mut (*s);
            _return = crate::take(_low1);
            drop _low1;
        }
        drop s;
    }
    "
    );
}

#[test]
fn short_circuit_becomes_an_if() {
    assert_body!(
        r#"
        fn side_effect() -> bool {
            true
        }

        fn both(a: bool) -> bool {
            a && side_effect()
        }

        fn main() {}
        "#,
        "both",
        @"
    fn both(a: bool) -> bool {
        let _return: bool;

        _return = a;
        if _return {
            _return = crate::side_effect();
        }
        drop a;
    }
    "
    );
}

#[test]
fn nested_blocks_shadow_names() {
    assert_body!(
        r#"
        fn shadow() -> u32 {
            let x = 1u32;
            {
                let x = 2u32;
                x
            }
        }

        fn main() {}
        "#,
        "shadow",
        @"
    fn shadow() -> u32 {
        let x_1: u32;
        let x_2: u32;
        let _return: u32;

        x_1 = 1u32;
        {
            x_2 = 2u32;
            _return = x_2;
            drop x_2;
        }
        drop x_1;
    }
    "
    );
}

#[test]
fn struct_literal_reorders_fields_and_expands_rest() {
    assert_body!(
        r#"
        struct S {
            a: u32,
            b: u32,
            c: u32,
        }

        fn build(base: S) -> S {
            S { b: 1u32, ..base }
        }

        fn main() {}
        "#,
        "build",
        @"
    fn build(base: crate::S) -> crate::S {
        let _return: crate::S;
        let _low1: u32;
        flags base.a, base.c;

        {
            _low1 = 1u32;
            _return = crate::S { a: base.a, b: _low1, c: base.c };
            drop _low1;
        }
        drop base;
    }
    "
    );
}

#[test]
fn field_access_is_a_projection() {
    assert_body!(
        r#"
        struct S {
            a: u32,
            b: u32,
        }

        fn read(s: S) -> u32 {
            s.b
        }

        fn main() {}
        "#,
        "read",
        @"
    fn read(s: crate::S) -> u32 {
        let _return: u32;
        flags s.b;

        _return = s.b;
        drop s;
    }
    "
    );
}

/// A field moved away needs a flag of its own: the struct's own flag comes to mean "the rest
/// of it", and the drop at the end of the scope consults both.
#[test]
fn partial_move_gives_the_moved_field_a_flag() {
    assert_body!(
        r#"
        struct S(u32);
        struct P {
            a: S,
            b: S,
        }

        fn take(s: S) {}

        fn split(p: P) {
            take(p.a);
        }

        fn main() {}
        "#,
        "split",
        @"
    fn split(p: crate::P) -> () {
        let _return: ();
        let _low1: ();
        flags p.a;

        {
            _low1 = crate::take(p.a);
            drop _low1;
        }
        drop p;
    }
    "
    );
}

#[test]
fn copy_field_is_still_listed_as_a_flag() {
    assert_body!(
        r#"
        struct P {
            a: u32,
            b: u32,
        }

        fn take(v: u32) {}

        fn split(p: P) {
            take(p.a);
        }

        fn main() {}
        "#,
        "split",
        @"
    fn split(p: crate::P) -> () {
        let _return: ();
        let _low1: ();
        flags p.a;

        {
            _low1 = crate::take(p.a);
            drop _low1;
        }
        drop p;
    }
    "
    );
}

#[test]
fn match_with_a_guard() {
    assert_body!(
        r#"
        enum E {
            A,
            B,
        }

        fn classify(e: E, flag: bool) -> u32 {
            match e {
                E::A if flag => 1u32,
                E::A => 2u32,
                E::B => 3u32,
            }
        }

        fn main() {}
        "#,
        "classify",
        @"
    fn classify(e: crate::E, flag: bool) -> u32 {
        let _return: u32;

        match e {
            E::A if { flag } => {
                _return = 1u32;
            },
            E::A => {
                _return = 2u32;
            },
            E::B => {
                _return = 3u32;
            },
        }
        drop flag, e;
    }
    "
    );
}

#[test]
fn method_calls_and_references() {
    assert_body!(
        r#"
        struct S {
            a: u32,
        }

        impl S {
            fn get(&self) -> u32 {
                self.a
            }
        }

        fn call(s: S) -> u32 {
            s.get()
        }

        fn main() {}
        "#,
        "call",
        @"
    fn call(s: crate::S) -> u32 {
        let _return: u32;
        let _low1: &crate::S;

        {
            _low1 = &s;
            _return = crate::{impl}::get(_low1);
            drop _low1;
        }
        drop s;
    }
    "
    );
}

#[test]
fn destructuring_let_binds_a_pattern() {
    assert_body!(
        r#"
        fn split() -> u32 {
            let pair = (1u32, 2u32);
            let (a, b) = pair;
            a + b
        }

        fn main() {}
        "#,
        "split",
        @"
    fn split() -> u32 {
        let pair: (u32, u32);
        let a: u32;
        let b: u32;
        let _return: u32;
        let _low1: u32;
        let _low2: u32;
        flags pair.0, pair.1;

        {
            _low1 = 1u32;
            _low2 = 2u32;
            pair = (_low1, _low2);
            drop _low2, _low1;
        }
        let (a , b) = pair;
        _return = core::ops::arith::{impl}::add(a, b);
        drop b, a, pair;
    }
    "
    );
}

#[test]
fn argument_pattern_is_bound_from_its_own_local() {
    assert_body!(
        r#"
        fn sum((a, b): (u32, u32), c: u32) -> u32 {
            a + b + c
        }

        fn main() {}
        "#,
        "sum",
        @"
    fn sum(_arg1: (u32, u32), c: u32) -> u32 {
        let a: u32;
        let b: u32;
        let _return: u32;
        let _low2: u32;
        flags _arg1.0, _arg1.1;

        let (a , b) = _arg1;
        {
            _low2 = core::ops::arith::{impl}::add(a, b);
            _return = core::ops::arith::{impl}::add(_low2, c);
            drop _low2;
        }
        drop c, b, a, _arg1;
    }
    "
    );
}

#[test]
fn argument_pattern_is_dropped_after_its_bindings() {
    assert_body!(
        r#"
        struct S;

        impl Drop for S {
            fn drop(&mut self) {}
        }

        struct Point {
            x: u32,
            y: u32,
        }

        fn first((a, _): (S, S), Point { x, y: mut y }: Point, _: S) -> S {
            y += x;
            a
        }

        fn main() {}
        "#,
        "first",
        @"
    fn first(_arg1: (crate::S, crate::S), _arg2: crate::Point, _arg3: crate::S) -> crate::S {
        let a: crate::S;
        let x: u32;
        let y: u32;
        let _return: crate::S;
        let _low4: &mut u32;
        let _low5: ();
        flags _arg1.0, _arg2.x, _arg2.y;

        let (a , _) = _arg1;
        let Point { x , y : mut y } = _arg2;
        let _ = _arg3;
        {
            _low4 = &mut y;
            _low5 = core::ops::arith::{impl}::add_assign(_low4, x);
            drop _low5, _low4;
        }
        _return = a;
        drop _arg3, y, x, _arg2, a, _arg1;
    }
    "
    );
}

// Looking through a reference leaves no trace in the statement: the pattern is the one the
// source wrote, and only the types of the bindings show that they borrow.
#[test]
fn pattern_behind_reference_binds_references() {
    assert_body!(
        r#"
        fn sum(pair: &mut (u32, u32)) -> u32 {
            let (a, b) = pair;
            *a = 1u32;
            *a + *b
        }

        fn main() {}
        "#,
        "sum",
        @"
    fn sum(pair: &mut (u32, u32)) -> u32 {
        let a: &mut u32;
        let b: &mut u32;
        let _return: u32;
        let _low1: u32;

        let (a , b) = pair;
        {
            _low1 = 1u32;
            (*a) = _low1;
            drop _low1;
        }
        _return = core::ops::arith::{impl}::add((*a), (*b));
        drop b, a, pair;
    }
    "
    );
}

// A slice pattern stays one `Bind`: its literal is materialized ahead of it like any other,
// and each element it can move out gets a flag, counted from the end after `..`.
#[test]
fn slice_pattern_binds_elements_and_flags_them() {
    assert_body!(
        r#"
        struct Owned(u32);

        fn pick(array: [Owned; 4]) -> u32 {
            let numbers = [1u32, 2u32];
            let [1u32, n] = numbers else {
                return 0u32;
            };
            let [first, .., last] = array;
            first.0 + last.0 + n
        }

        fn main() {}
        "#,
        "pick",
        @"
    fn pick(array: [crate::Owned; 4]) -> u32 {
        let numbers: [u32; 2];
        let n: u32;
        let first: crate::Owned;
        let last: crate::Owned;
        let _return: u32;
        let _low1: u32;
        let _low2: u32;
        let _low3: u32;
        let _low4: u32;
        flags array.0, array.3, numbers.1, first.0, last.0;

        {
            _low1 = 1u32;
            _low2 = 2u32;
            numbers = [_low1, _low2];
            drop _low2, _low1;
        }
        {
            _low3 = 1u32;
            let [1u32 , n] = numbers else {
                _return = 0u32;
                return;
            };
            drop _low3;
        }
        let [first , .. , last] = array;
        {
            _low4 = core::ops::arith::{impl}::add(first.0, last.0);
            _return = core::ops::arith::{impl}::add(_low4, n);
            drop _low4;
        }
        drop last, first, n, numbers, array;
    }
    "
    );
}

#[test]
fn literal_and_const_patterns_materialize_their_values() {
    assert_body!(
        r#"
        const LIMIT: u32 = 10u32;

        fn classify(n: u32) -> u32 {
            match n {
                0u32 => 1u32,
                LIMIT => 2u32,
                _ => 3u32,
            }
        }

        fn main() {}
        "#,
        "classify",
        @"
    fn classify(n: u32) -> u32 {
        let _return: u32;
        let _low1: u32;
        let _low2: u32;

        {
            _low1 = 0u32;
            _low2 = LIMIT;
            match n {
                0u32 [_low1] => {
                    _return = 1u32;
                },
                LIMIT [_low2] => {
                    _return = 2u32;
                },
                _ => {
                    _return = 3u32;
                },
            }
            drop _low2, _low1;
        }
        drop n;
    }
    "
    );
}

#[test]
fn deref_through_trait_impl_becomes_a_call_and_a_projection() {
    assert_body!(
        r#"
        use core::ops::Deref;

        struct MyBox {
            value: i32,
        }

        impl Deref for MyBox {
            type Target = i32;
            fn deref(&self) -> &i32 {
                &self.value
            }
        }

        fn read(b: MyBox) -> i32 {
            *b
        }

        fn main() {}
        "#,
        "read",
        @"
    fn read(b: crate::MyBox) -> i32 {
        let _return: i32;
        let _low1: &crate::MyBox;
        let _low2: &i32;

        {
            _low1 = &b;
            _low2 = crate::{impl}::deref(_low1);
            _return = (*_low2);
            drop _low2, _low1;
        }
        drop b;
    }
    "
    );
}

/// A compound assignment is a call like any other operator, with one twist worth seeing:
/// the place is lifted into a `&mut` temporary and handed over as the receiver, and the
/// call itself yields `()`.
#[test]
fn compound_assignment_borrows_the_place() {
    assert_body!(
        r#"
        fn bump(a: u32, b: u32) -> u32 {
            let mut sum = a;
            sum += b;
            sum
        }

        fn main() {}
        "#,
        "bump",
        @"
    fn bump(a: u32, b: u32) -> u32 {
        let sum: u32;
        let _return: u32;
        let _low1: &mut u32;
        let _low2: ();

        sum = a;
        {
            _low1 = &mut sum;
            _low2 = core::ops::arith::{impl}::add_assign(_low1, b);
            drop _low2, _low1;
        }
        _return = sum;
        drop sum, b, a;
    }
    "
    );
}

/// Indexing is the same shape as a deref: a call that returns a reference, and a `Deref`
/// projection on what came back. That projection is why `a[i]` needs no support of its own
/// below analysis -- it is already a place.
#[test]
fn index_becomes_a_call_and_a_projection() {
    assert_body!(
        r#"
        use core::ops::Index;

        struct Pair {
            a: i64,
            b: i64,
        }

        impl Index<usize> for Pair {
            type Output = i64;
            fn index(&self, i: usize) -> &i64 {
                if i == 0 { &self.a } else { &self.b }
            }
        }

        fn read(p: Pair) -> i64 {
            p[1]
        }

        fn main() {}
        "#,
        "read",
        @"
    fn read(p: crate::Pair) -> i64 {
        let _return: i64;
        let _low1: &crate::Pair;
        let _low2: usize;
        let _low3: &i64;

        {
            _low1 = &p;
            _low2 = 1;
            _low3 = crate::{impl}::index(_low1, _low2);
            _return = (*_low3);
            drop _low3, _low2, _low1;
        }
        drop p;
    }
    "
    );
}

/// The same expression on the left of an assignment: the place is borrowed mutably and the
/// call goes to `index_mut`, with the assignment writing through the projection.
#[test]
fn index_assignment_borrows_the_place_mutably() {
    assert_body!(
        r#"
        use core::ops::{Index, IndexMut};

        struct Pair {
            a: i64,
            b: i64,
        }

        impl Index<usize> for Pair {
            type Output = i64;
            fn index(&self, i: usize) -> &i64 {
                if i == 0 { &self.a } else { &self.b }
            }
        }

        impl IndexMut<usize> for Pair {
            fn index_mut(&mut self, i: usize) -> &mut i64 {
                if i == 0 { &mut self.a } else { &mut self.b }
            }
        }

        fn write(p: &mut Pair) {
            p[1] = 3;
        }

        fn main() {}
        "#,
        "write",
        @"
    fn write(p: &mut crate::Pair) -> () {
        let _return: ();
        let _low1: i64;
        let _low2: &mut crate::Pair;
        let _low3: usize;
        let _low4: &mut i64;

        {
            _low1 = 3;
            _low2 = &mut (*p);
            _low3 = 1;
            _low4 = crate::{impl}::index_mut(_low2, _low3);
            (*_low4) = _low1;
            drop _low4, _low3, _low2, _low1;
        }
        drop p;
    }
    "
    );
}

/// A mutable index whose base is only indexable after a `Deref` step. The snapshot is the
/// precise proof that the chain goes through `deref_mut` rather than `deref`, which an
/// output assertion cannot show.
#[test]
fn mutable_index_through_deref_uses_deref_mut() {
    assert_body!(
        r#"
        use core::ops::{Deref, DerefMut, Index, IndexMut};

        struct Pair {
            a: i64,
            b: i64,
        }

        impl Index<usize> for Pair {
            type Output = i64;
            fn index(&self, i: usize) -> &i64 {
                if i == 0 { &self.a } else { &self.b }
            }
        }

        impl IndexMut<usize> for Pair {
            fn index_mut(&mut self, i: usize) -> &mut i64 {
                if i == 0 { &mut self.a } else { &mut self.b }
            }
        }

        struct Holder {
            pair: Pair,
        }

        impl Deref for Holder {
            type Target = Pair;
            fn deref(&self) -> &Pair {
                &self.pair
            }
        }

        impl DerefMut for Holder {
            fn deref_mut(&mut self) -> &mut Pair {
                &mut self.pair
            }
        }

        fn write(h: &mut Holder) {
            h[0] = 9;
        }

        fn main() {}
        "#,
        "write",
        @"
    fn write(h: &mut crate::Holder) -> () {
        let _return: ();
        let _low1: i64;
        let _low2: &mut crate::Holder;
        let _low3: &mut crate::Pair;
        let _low4: &mut crate::Pair;
        let _low5: usize;
        let _low6: &mut i64;

        {
            _low1 = 9;
            _low2 = &mut (*h);
            _low3 = crate::{impl}::deref_mut(_low2);
            _low4 = &mut (*_low3);
            _low5 = 0;
            _low6 = crate::{impl}::index_mut(_low4, _low5);
            (*_low6) = _low1;
            drop _low6, _low5, _low4, _low3, _low2, _low1;
        }
        drop h;
    }
    "
    );
}

#[test]
fn array_literal_becomes_an_aggregate() {
    assert_body!(
        r#"
        fn build() -> [u8; 3] {
            [1, 2, 3]
        }

        fn main() {}
        "#,
        "build",
        @"
    fn build() -> [u8; 3] {
        let _return: [u8; 3];
        let _low1: u8;
        let _low2: u8;
        let _low3: u8;

        {
            _low1 = 1;
            _low2 = 2;
            _low3 = 3;
            _return = [_low1, _low2, _low3];
            drop _low3, _low2, _low1;
        }
    }
    "
    );
}

#[test]
fn repeat_becomes_a_repeat_rvalue() {
    assert_body!(
        r#"
        fn build() -> [u8; 4] {
            [7; 4]
        }

        fn main() {}
        "#,
        "build",
        @"
    fn build() -> [u8; 4] {
        let _return: [u8; 4];
        let _low1: u8;

        {
            _low1 = 7;
            _return = [_low1; 4];
            drop _low1;
        }
    }
    "
    );
}

/// The count is a `ConstParameterValue`, so a const-generic length survives lowering as the
/// parameter itself and is only turned into a number when the call site substitutes it.
#[test]
fn repeat_keeps_a_const_generic_count() {
    assert_body!(
        r#"
        fn build<const N: usize>() -> [u8; N] {
            [7; N]
        }

        fn main() {
            println!("{}", build::<3>());
        }
        "#,
        "build",
        @"
    fn build() -> [u8; N] {
        let _return: [u8; N];
        let _low1: u8;

        {
            _low1 = 7;
            _return = [_low1; N];
            drop _low1;
        }
    }
    "
    );
}

/// An array is dropped by a single statement, like any other aggregate: the walk over its
/// elements belongs to execution, which knows the length, not to the lowering.
#[test]
fn array_is_dropped_as_a_whole() {
    assert_body!(
        r#"
        struct S(u32);

        impl Drop for S {
            fn drop(&mut self) {}
        }

        fn build() {
            let a = [S(1), S(2)];
        }

        fn main() {}
        "#,
        "build",
        @"
    fn build() -> () {
        let a: [crate::S; 2];
        let _return: ();
        let _low1: u32;
        let _low2: crate::S;
        let _low3: u32;
        let _low4: crate::S;

        {
            _low1 = 1;
            _low2 = crate::S(_low1);
            _low3 = 2;
            _low4 = crate::S(_low3);
            a = [_low2, _low4];
            drop _low4, _low3, _low2, _low1;
        }
        drop a;
    }
    "
    );
}

/// Unsizing an array is a reborrow: `&a` becomes `&*(&a)`, the same shape every coercion
/// takes. The inner one is the `&[T; N]` the source asked for, the `*` reaches the array's
/// place, and the outer `&` is where the length is written -- no conversion of its own.
#[test]
fn unsizing_an_array_is_a_reborrow() {
    assert_body!(
        r#"
        fn show(s: &[u32]) {
            println!("{}", s);
        }

        fn main() {
            let a = [1u32, 2, 3];
            show(&a);
        }
        "#,
        "main",
        @"
    fn main() -> () {
        let a: [u32; 3];
        let _return: ();
        let _low1: u32;
        let _low2: u32;
        let _low3: u32;
        let _low4: &[u32; 3];
        let _low5: &[u32];
        let _low6: ();

        {
            _low1 = 1u32;
            _low2 = 2;
            _low3 = 3;
            a = [_low1, _low2, _low3];
            drop _low3, _low2, _low1;
        }
        {
            _low4 = &a;
            _low5 = &(*_low4);
            _low6 = crate::show(_low5);
            drop _low6, _low5, _low4;
        }
        drop a;
    }
    "
    );
}

/// Each `as` arrives here as the one conversion analysis chose, so the rendering names the
/// action and not the destination type: `bits` copies the bytes, `thin` keeps an address and
/// drops the metadata, `slice[n]` writes an address and a length, `addr` turns an integer
/// into an address, and every other numeric cast is shown as the scalar it produces. The
/// type each result lands in is in its `let` above.
#[test]
fn a_cast_lowers_to_the_action_analysis_chose() {
    assert_body!(
        r#"
        fn main() {
            let a = [1u32, 2, 3];
            let narrow = 300i32 as u8;
            let slice = &a as &[u32];
            let pointer = &a as *const [u32; 3];
            let address = pointer as usize;
            let back = address as *const u32;
            let wide = &a as *const [u32];
            let thin = wide as *const u32;
        }
        "#,
        "main",
        @"
    fn main() -> () {
        let a: [u32; 3];
        let narrow: u8;
        let slice: &[u32];
        let pointer: *const [u32; 3];
        let address: usize;
        let back: *const u32;
        let wide: *const [u32];
        let thin: *const u32;
        let _return: ();
        let _low1: u32;
        let _low2: u32;
        let _low3: u32;
        let _low4: i32;
        let _low5: &[u32; 3];
        let _low6: &[u32; 3];
        let _low7: &[u32; 3];

        {
            _low1 = 1u32;
            _low2 = 2;
            _low3 = 3;
            a = [_low1, _low2, _low3];
            drop _low3, _low2, _low1;
        }
        {
            _low4 = 300i32;
            narrow = _low4 as u8;
            drop _low4;
        }
        {
            _low5 = &a;
            slice = _low5 as slice[3];
            drop _low5;
        }
        {
            _low6 = &a;
            pointer = _low6 as bits;
            drop _low6;
        }
        address = pointer as usize;
        back = address as addr;
        {
            _low7 = &a;
            wide = _low7 as slice[3];
            drop _low7;
        }
        thin = wide as thin;
        drop thin, wide, back, address, pointer, slice, narrow, a;
    }
    "
    );
}

/// `if let` lowers to a two-armed `match`.
#[test]
fn if_let() {
    assert_body!(
        r#"
        enum E {
            A(u32),
            B,
        }

        fn get(e: E) -> u32 {
            if let E::A(inner) = e { inner } else { 7u32 }
        }

        fn main() {}
        "#,
        "get",
        @"
    fn get(e: crate::E) -> u32 {
        let inner: u32;
        let _return: u32;
        flags e.0;

        match e {
            E::A (inner) => {
                _return = inner;
            },
            _ => {
                _return = 7u32;
            },
        }
        drop e;
    }
    "
    );
}

/// A temporary of the scrutinee has to be dropped before the `else` branch runs, so the
/// `else` cannot be the wildcard arm: it follows the frame, behind a flag the then branch
/// clears.
#[test]
fn if_let_with_a_temporary_runs_else_after_the_frame() {
    assert_body!(
        r#"
        fn make() -> Option<u32> {
            None
        }
        fn get() -> u32 {
            if let Some(inner) = make() {
                inner
            } else {
                7u32
            }
        }
        fn main() {}
        "#,
        "get",
        @"
    fn get() -> u32 {
        let inner: u32;
        let _return: u32;
        let _low2: core::option::Option<u32>;
        flags _low2.0;

        '_if1: {
            {
                _low2 = crate::make();
                match _low2 {
                    Some (inner) => {
                        _return = inner;
                        break '_if1;
                    },
                    _ => {},
                }
                drop _low2;
            }
            _return = 7u32;
        }
    }
    "
    );
}

/// The subconditions of a let chain nest: a `match` for a `let`, an `if` for a plain condition,
/// with the then branch innermost. The `else` follows the whole nest.
#[test]
fn let_chain() {
    assert_body!(
        r#"
        fn get(a: Option<u32>, b: Option<u32>, c: bool) -> u32 {
            let v = if let Some(x) = a
                && c
                && let Some(y) = b
            {
                y
            } else {
                7u32
            };
            v
        }
        fn main() {}
        "#,
        "get",
        @"
    fn get(a: core::option::Option<u32>, b: core::option::Option<u32>, c: bool) -> u32 {
        let v: u32;
        let x: u32;
        let y: u32;
        let _return: u32;
        flags a.0, b.0;

        '_if1: {
            match a {
                Some (x) => {
                    if c {
                        match b {
                            Some (y) => {
                                v = y;
                                break '_if1;
                            },
                            _ => {},
                        }
                    }
                },
                _ => {},
            }
            v = 7u32;
        }
        _return = v;
        drop v, c, b, a;
    }
    "
    );
}

/// Without an `else` there is nothing to run when a subcondition fails, and no flag.
#[test]
fn let_chain_without_else() {
    assert_body!(
        r#"
        fn get(a: Option<u32>, c: bool) {
            if let Some(x) = a
                && c
            {
                let y = x;
            }
        }
        fn main() {}
        "#,
        "get",
        @"
    fn get(a: core::option::Option<u32>, c: bool) -> () {
        let x: u32;
        let y: u32;
        let _return: ();
        flags a.0;

        match a {
            Some (x) => {
                if c {
                    y = x;
                    drop y;
                }
            },
            _ => {},
        }
        drop c, a;
    }
    "
    );
}

/// `while let` is a `loop` around a two-armed `match` whose wildcard arm leaves the loop.
#[test]
fn while_let() {
    assert_body!(
        r#"
        fn make() -> Option<u32> {
            None
        }
        fn get() {
            while let Some(x) = make() {
                let y = x;
            }
        }
        fn main() {}
        "#,
        "get",
        @"
    fn get() -> () {
        let x: u32;
        let y: u32;
        let _return: ();
        let _low1: core::option::Option<u32>;
        flags _low1.0;

        loop {
            {
                _low1 = crate::make();
                match _low1 {
                    Some (x) => {
                        y = x;
                        drop y;
                    },
                    _ => {
                        break;
                    },
                }
                drop _low1;
            }
        }
    }
    "
    );
}

/// Every subcondition of a `while` chain leaves the loop when it fails.
#[test]
fn while_let_chain() {
    assert_body!(
        r#"
        fn get(a: Option<u32>, c: bool) {
            'outer: while c && let Some(x) = a {
                let y = x;
            }
        }
        fn main() {}
        "#,
        "get",
        @"
    fn get(a: core::option::Option<u32>, c: bool) -> () {
        let x: u32;
        let y: u32;
        let _return: ();
        flags a.0;

        'outer: loop {
            if c {
                match a {
                    Some (x) => {
                        y = x;
                        drop y;
                    },
                    _ => {
                        break 'outer;
                    },
                }
            } else {
                break 'outer;
            }
        }
        drop c, a;
    }
    "
    );
}

/// A union literal carries one operand and the field it initializes, so the rendering has
/// to name that field rather than the first one.
#[test]
fn union_literal() {
    assert_body!(
        r#"
        union Bits {
            i: u32,
            f: f32,
        }

        fn build() -> Bits {
            Bits { f: 1.5 }
        }

        fn main() {}
        "#,
        "build",
        @"
    fn build() -> crate::Bits {
        let _return: crate::Bits;
        let _low1: f32;

        {
            _low1 = 1.5;
            _return = crate::Bits { f: _low1 };
            drop _low1;
        }
    }
    "
    );
}

/// Unsizing to a trait object is a cast like any other: the action says what it does, and the
/// vtable it points at is not part of the rendering because its address is not stable.
#[test]
fn unsizes_a_reference_to_a_trait_object() {
    assert_body!(
        r#"
        trait Print {
            fn print(&self);
        }

        struct S;

        impl Print for S {
            fn print(&self) {}
        }

        fn erase(s: &S) -> &dyn Print {
            s as &dyn Print
        }

        fn main() {}
        "#,
        "erase",
        @"
    fn erase(s: &crate::S) -> &dyn crate::Print {
        let _return: &dyn crate::Print;

        _return = s as dyn crate::Print;
        drop s;
    }
    "
    );
}

#[test]
fn let_keeps_the_temporary_it_borrows() {
    assert_body!(
        r#"
        struct S;

        fn make() -> S {
            S
        }

        fn touch(_: &S) {}

        fn run() {
            let kept = &make();
            touch(&make());
            touch(kept);
        }

        fn main() {}
        "#,
        "run",
        @"
    fn run() -> () {
        let kept: &crate::S;
        let _return: ();
        let _low1: crate::S;
        let _low2: crate::S;
        let _low3: &crate::S;
        let _low4: ();
        let _low5: ();

        _low1 = crate::make();
        kept = &_low1;
        {
            _low2 = crate::make();
            _low3 = &_low2;
            _low4 = crate::touch(_low3);
            drop _low4, _low3, _low2;
        }
        {
            _low5 = crate::touch(kept);
            drop _low5;
        }
        drop kept, _low1;
    }
    "
    );
}

#[test]
fn types_written_with_lifetimes_stay_where_they_are_written() {
    assert_body!(
        r#"
        fn first<'a>(pair: (&'a u32, u32), other: &'a u32) -> u32 {
            let (kept, _): (&'a u32, u32) = pair;
            let cast = other as &'a u32;
            *kept + *cast
        }

        fn main() {}
        "#,
        "first",
        @"
    fn first(pair: (&u32, u32), other: &u32) -> u32 {
        let kept: &u32;
        let cast: &u32;
        let _return: u32;
        flags pair.0;

        ascribe pair: (&u32, u32);
        let (kept , _) = pair;
        cast = other as bits;
        _return = core::ops::arith::{impl}::add((*kept), (*cast));
        drop cast, kept, other, pair;
    }
    "
    );
}
