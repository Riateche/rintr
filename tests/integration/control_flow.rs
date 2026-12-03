//! Snapshot tests for the control-flow graph the borrow checker builds from a lowered body.
//!
//! Each line is one node: what it does, then the nodes that may follow it. Compare with the
//! lowered body of the same code, which is what the graph is built from.

use crate::assert_cfg;

#[test]
fn straight_line() {
    assert_cfg!(
        r#"
        fn add(a: u32, b: u32) -> u32 {
            let sum = a + b;
            sum
        }

        fn main() {}
        "#,
        "add",
        @"
    0: entry -> 1
    1: sum = core::ops::arith::{impl}::add(a, b) -> 2
    2: _return = sum -> 3
    3: drop sum -> 4
    4: storage_dead sum -> 5
    5: drop b -> 6
    6: drop a -> 7
    7: return
    "
    );
}

#[test]
fn if_else_joins() {
    assert_cfg!(
        r#"
        fn pick(c: bool) -> u32 {
            let x;
            if c {
                x = 1;
            } else {
                x = 2;
            }
            x
        }

        fn main() {}
        "#,
        "pick",
        @"
    0: entry -> 1
    1: inspect c -> 2, 6
    2: _low1 = 1 -> 3
    3: x = _low1 -> 4
    4: drop _low1 -> 5
    5: storage_dead _low1 -> 10
    6: _low2 = 2 -> 7
    7: x = _low2 -> 8
    8: drop _low2 -> 9
    9: storage_dead _low2 -> 10
    10: _return = x -> 11
    11: drop x -> 12
    12: storage_dead x -> 13
    13: drop c -> 14
    14: return
    "
    );
}

#[test]
fn if_without_else_can_skip_the_branch() {
    assert_cfg!(
        r#"
        fn bump(c: bool) -> u32 {
            let mut x = 1;
            if c {
                x = 2;
            }
            x
        }

        fn main() {}
        "#,
        "bump",
        @"
    0: entry -> 1
    1: x = 1 -> 2
    2: inspect c -> 3, 7
    3: _low1 = 2 -> 4
    4: x = _low1 -> 5
    5: drop _low1 -> 6
    6: storage_dead _low1 -> 7
    7: _return = x -> 8
    8: drop x -> 9
    9: storage_dead x -> 10
    10: drop c -> 11
    11: return
    "
    );
}

#[test]
fn loop_break_and_continue() {
    assert_cfg!(
        r#"
        fn count(n: u32) -> u32 {
            let mut i = 0;
            loop {
                if i == n {
                    break;
                }
                i += 1;
                if i == 3 {
                    continue;
                }
                i += 1;
            }
            i
        }

        fn main() {}
        "#,
        "count",
        @"
    0: entry -> 1
    1: i = 0 -> 2
    2: loop -> 3
    3: _low1 = &i -> 4
    4: _low2 = &n -> 5
    5: _low3 = core::cmp::impls::{impl}::eq(_low1, _low2) -> 6
    6: drop _low2 -> 7
    7: storage_dead _low2 -> 8
    8: drop _low1 -> 9
    9: storage_dead _low1 -> 10
    10: inspect _low3 -> 11, 13
    11: drop _low3 -> 12
    12: storage_dead _low3 -> 48
    13: drop _low3 -> 14
    14: storage_dead _low3 -> 15
    15: _low4 = &mut i -> 16
    16: _low5 = 1 -> 17
    17: _low6 = core::ops::arith::{impl}::add_assign(_low4, _low5) -> 18
    18: drop _low6 -> 19
    19: storage_dead _low6 -> 20
    20: drop _low5 -> 21
    21: storage_dead _low5 -> 22
    22: drop _low4 -> 23
    23: storage_dead _low4 -> 24
    24: _low7 = &i -> 25
    25: _low8 = 3 -> 26
    26: _low9 = &_low8 -> 27
    27: _low10 = core::cmp::impls::{impl}::eq(_low7, _low9) -> 28
    28: drop _low9 -> 29
    29: storage_dead _low9 -> 30
    30: drop _low8 -> 31
    31: storage_dead _low8 -> 32
    32: drop _low7 -> 33
    33: storage_dead _low7 -> 34
    34: inspect _low10 -> 35, 37
    35: drop _low10 -> 36
    36: storage_dead _low10 -> 2
    37: drop _low10 -> 38
    38: storage_dead _low10 -> 39
    39: _low11 = &mut i -> 40
    40: _low12 = 1 -> 41
    41: _low13 = core::ops::arith::{impl}::add_assign(_low11, _low12) -> 42
    42: drop _low13 -> 43
    43: storage_dead _low13 -> 44
    44: drop _low12 -> 45
    45: storage_dead _low12 -> 46
    46: drop _low11 -> 47
    47: storage_dead _low11 -> 2
    48: _return = i -> 49
    49: drop i -> 50
    50: storage_dead i -> 51
    51: drop n -> 52
    52: return
    "
    );
}

#[test]
fn loop_without_break_has_nothing_after_it() {
    assert_cfg!(
        r#"
        fn forever() -> u32 {
            let mut i = 0;
            loop {
                i += 1;
            }
        }

        fn main() {}
        "#,
        "forever",
        @"
    0: entry -> 1
    1: i = 0 -> 2
    2: loop -> 3
    3: _low1 = &mut i -> 4
    4: _low2 = 1 -> 5
    5: _low3 = core::ops::arith::{impl}::add_assign(_low1, _low2) -> 6
    6: drop _low3 -> 7
    7: storage_dead _low3 -> 8
    8: drop _low2 -> 9
    9: storage_dead _low2 -> 10
    10: drop _low1 -> 11
    11: storage_dead _low1 -> 2
    "
    );
}

#[test]
fn while_loop() {
    assert_cfg!(
        r#"
        fn sum(n: u32) -> u32 {
            let mut total = 0;
            let mut i = 0;
            while i < n {
                total += i;
                i += 1;
            }
            total
        }

        fn main() {}
        "#,
        "sum",
        @"
    0: entry -> 1
    1: total = 0 -> 2
    2: i = 0 -> 3
    3: loop -> 4
    4: _low1 = &i -> 5
    5: _low2 = &n -> 6
    6: _low3 = core::cmp::impls::{impl}::lt(_low1, _low2) -> 7
    7: drop _low2 -> 8
    8: storage_dead _low2 -> 9
    9: drop _low1 -> 10
    10: storage_dead _low1 -> 11
    11: inspect _low3 -> 12, 27
    12: _low4 = &mut total -> 13
    13: _low5 = core::ops::arith::{impl}::add_assign(_low4, i) -> 14
    14: drop _low5 -> 15
    15: storage_dead _low5 -> 16
    16: drop _low4 -> 17
    17: storage_dead _low4 -> 18
    18: _low6 = &mut i -> 19
    19: _low7 = 1 -> 20
    20: _low8 = core::ops::arith::{impl}::add_assign(_low6, _low7) -> 21
    21: drop _low8 -> 22
    22: storage_dead _low8 -> 23
    23: drop _low7 -> 24
    24: storage_dead _low7 -> 25
    25: drop _low6 -> 26
    26: storage_dead _low6 -> 29
    27: drop _low3 -> 28
    28: storage_dead _low3 -> 31
    29: drop _low3 -> 30
    30: storage_dead _low3 -> 3
    31: _return = total -> 32
    32: drop i -> 33
    33: storage_dead i -> 34
    34: drop total -> 35
    35: storage_dead total -> 36
    36: drop n -> 37
    37: return
    "
    );
}

#[test]
fn jump_drops_every_scope_it_leaves() {
    assert_cfg!(
        r#"
        struct S;

        fn find(n: u32) -> u32 {
            let found;
            'outer: loop {
                let a = S;
                loop {
                    let b = S;
                    if n == 1 {
                        found = 1;
                        break 'outer;
                    }
                    if n == 2 {
                        continue 'outer;
                    }
                    if n == 3 {
                        break;
                    }
                }
            }
            found
        }

        fn main() {}
        "#,
        "find",
        @"
    0: entry -> 1
    1: loop -> 2
    2: a = crate::S -> 3
    3: loop -> 4
    4: b = crate::S -> 5
    5: _low1 = &n -> 6
    6: _low2 = 1 -> 7
    7: _low3 = &_low2 -> 8
    8: _low4 = core::cmp::impls::{impl}::eq(_low1, _low3) -> 9
    9: drop _low3 -> 10
    10: storage_dead _low3 -> 11
    11: drop _low2 -> 12
    12: storage_dead _low2 -> 13
    13: drop _low1 -> 14
    14: storage_dead _low1 -> 15
    15: inspect _low4 -> 16, 26
    16: _low5 = 1 -> 17
    17: found = _low5 -> 18
    18: drop _low5 -> 19
    19: storage_dead _low5 -> 20
    20: drop _low4 -> 21
    21: storage_dead _low4 -> 22
    22: drop b -> 23
    23: storage_dead b -> 24
    24: drop a -> 25
    25: storage_dead a -> 68
    26: drop _low4 -> 27
    27: storage_dead _low4 -> 28
    28: _low6 = &n -> 29
    29: _low7 = 2 -> 30
    30: _low8 = &_low7 -> 31
    31: _low9 = core::cmp::impls::{impl}::eq(_low6, _low8) -> 32
    32: drop _low8 -> 33
    33: storage_dead _low8 -> 34
    34: drop _low7 -> 35
    35: storage_dead _low7 -> 36
    36: drop _low6 -> 37
    37: storage_dead _low6 -> 38
    38: inspect _low9 -> 39, 45
    39: drop _low9 -> 40
    40: storage_dead _low9 -> 41
    41: drop b -> 42
    42: storage_dead b -> 43
    43: drop a -> 44
    44: storage_dead a -> 1
    45: drop _low9 -> 46
    46: storage_dead _low9 -> 47
    47: _low10 = &n -> 48
    48: _low11 = 3 -> 49
    49: _low12 = &_low11 -> 50
    50: _low13 = core::cmp::impls::{impl}::eq(_low10, _low12) -> 51
    51: drop _low12 -> 52
    52: storage_dead _low12 -> 53
    53: drop _low11 -> 54
    54: storage_dead _low11 -> 55
    55: drop _low10 -> 56
    56: storage_dead _low10 -> 57
    57: inspect _low13 -> 58, 62
    58: drop _low13 -> 59
    59: storage_dead _low13 -> 60
    60: drop b -> 61
    61: storage_dead b -> 66
    62: drop _low13 -> 63
    63: storage_dead _low13 -> 64
    64: drop b -> 65
    65: storage_dead b -> 3
    66: drop a -> 67
    67: storage_dead a -> 1
    68: _return = found -> 69
    69: drop found -> 70
    70: storage_dead found -> 71
    71: drop n -> 72
    72: return
    "
    );
}

#[test]
fn return_drops_every_scope() {
    assert_cfg!(
        r#"
        struct S;

        fn early(c: bool) -> u32 {
            let a = S;
            {
                let b = S;
                if c {
                    return 1;
                }
            }
            2
        }

        fn main() {}
        "#,
        "early",
        @"
    0: entry -> 1
    1: a = crate::S -> 2
    2: b = crate::S -> 3
    3: inspect c -> 4, 11
    4: _return = 1 -> 5
    5: drop b -> 6
    6: storage_dead b -> 7
    7: drop a -> 8
    8: storage_dead a -> 9
    9: drop c -> 10
    10: return
    11: drop b -> 12
    12: storage_dead b -> 13
    13: _return = 2 -> 14
    14: drop a -> 15
    15: storage_dead a -> 16
    16: drop c -> 17
    17: return
    "
    );
}

#[test]
fn labeled_block() {
    assert_cfg!(
        r#"
        struct S;

        fn block(c: bool) -> u32 {
            let x = 'a: {
                let s = S;
                if c {
                    break 'a 1;
                }
                2
            };
            x
        }

        fn main() {}
        "#,
        "block",
        @"
    0: entry -> 1
    1: s = crate::S -> 2
    2: inspect c -> 3, 6
    3: x = 1 -> 4
    4: drop s -> 5
    5: storage_dead s -> 9
    6: x = 2 -> 7
    7: drop s -> 8
    8: storage_dead s -> 9
    9: _return = x -> 10
    10: drop x -> 11
    11: storage_dead x -> 12
    12: drop c -> 13
    13: return
    "
    );
}

#[test]
fn match_arms() {
    assert_cfg!(
        r#"
        fn describe(v: Option<u32>) -> u32 {
            match v {
                Some(x) => x,
                None => 0,
            }
        }

        fn main() {}
        "#,
        "describe",
        @"
    0: entry -> 1
    1: inspect v -> 2, 6
    2: bind Some (x) = v -> 3
    3: _return = x -> 4
    4: drop x -> 5
    5: storage_dead x -> 8
    6: bind None = v -> 7
    7: _return = 0 -> 8
    8: drop v -> 9
    9: return
    "
    );
}

#[test]
fn failed_guard_goes_on_to_later_arms() {
    assert_cfg!(
        r#"
        fn guarded(v: Option<u32>) -> u32 {
            match v {
                Some(x) if x > 1 => x,
                Some(y) => y + 1,
                None => 0,
            }
        }

        fn main() {}
        "#,
        "guarded",
        @"
    0: entry -> 1
    1: inspect v -> 2, 20, 27
    2: bind Some (x) = v -> 3
    3: _low1 = &x -> 4
    4: _low2 = 1 -> 5
    5: _low3 = &_low2 -> 6
    6: _low4 = core::cmp::impls::{impl}::gt(_low1, _low3) -> 7
    7: guard _low4 -> 8, 9
    8: storage_dead x -> 20, 27
    9: _return = x -> 10
    10: drop _low4 -> 11
    11: storage_dead _low4 -> 12
    12: drop _low3 -> 13
    13: storage_dead _low3 -> 14
    14: drop _low2 -> 15
    15: storage_dead _low2 -> 16
    16: drop _low1 -> 17
    17: storage_dead _low1 -> 18
    18: drop x -> 19
    19: storage_dead x -> 29
    20: bind Some (y) = v -> 21
    21: _low5 = 1 -> 22
    22: _return = core::ops::arith::{impl}::add(y, _low5) -> 23
    23: drop _low5 -> 24
    24: storage_dead _low5 -> 25
    25: drop y -> 26
    26: storage_dead y -> 29
    27: bind None = v -> 28
    28: _return = 0 -> 29
    29: drop v -> 30
    30: return
    "
    );
}

#[test]
fn let_else() {
    assert_cfg!(
        r#"
        fn unwrap(v: Option<u32>) -> u32 {
            let Some(x) = v else {
                return 0;
            };
            x
        }

        fn main() {}
        "#,
        "unwrap",
        @"
    0: entry -> 1
    1: inspect v -> 2, 3
    2: bind Some (x) = v -> 8
    3: _return = 0 -> 4
    4: drop x -> 5
    5: storage_dead x -> 6
    6: drop v -> 7
    7: return
    8: _return = x -> 9
    9: drop x -> 10
    10: storage_dead x -> 11
    11: drop v -> 12
    12: return
    "
    );
}

#[test]
fn if_let_else() {
    assert_cfg!(
        r#"
        fn get(v: Option<u32>) -> u32 {
            if let Some(x) = v { x } else { 0 }
        }

        fn main() {}
        "#,
        "get",
        @"
    0: entry -> 1
    1: inspect v -> 2, 6
    2: bind Some (x) = v -> 3
    3: _return = x -> 4
    4: drop x -> 5
    5: storage_dead x -> 8
    6: bind _ = v -> 7
    7: _return = 0 -> 8
    8: drop v -> 9
    9: return
    "
    );
}

#[test]
fn nothing_follows_a_call_that_never_returns() {
    assert_cfg!(
        r#"
        fn stop() -> ! {
            loop {}
        }

        fn check(c: bool) -> u32 {
            let x = 1;
            if c {
                stop();
            }
            x
        }

        fn main() {}
        "#,
        "check",
        @"
    0: entry -> 1
    1: x = 1 -> 2
    2: inspect c -> 3, 4
    3: _low1 = crate::stop()
    4: _return = x -> 5
    5: drop x -> 6
    6: storage_dead x -> 7
    7: drop c -> 8
    8: return
    "
    );
}

#[test]
fn temporaries_of_a_statement() {
    assert_cfg!(
        r#"
        struct S;

        impl S {
            fn len(&self) -> usize {
                0
            }
        }

        fn length() -> usize {
            let n = S.len();
            n
        }

        fn main() {}
        "#,
        "length",
        @"
    0: entry -> 1
    1: _low1 = crate::S -> 2
    2: _low2 = &_low1 -> 3
    3: n = crate::{impl}::len(_low2) -> 4
    4: drop _low2 -> 5
    5: storage_dead _low2 -> 6
    6: drop _low1 -> 7
    7: storage_dead _low1 -> 8
    8: _return = n -> 9
    9: drop n -> 10
    10: storage_dead n -> 11
    11: return
    "
    );
}
