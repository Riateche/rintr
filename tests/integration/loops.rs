use crate::{
    assert_error,
    runner::{assert_output, strip_code_block},
};

#[test]
fn basic_loop() {
    assert_output(
        r#"
        fn main() {
            let mut i = 0;
            while i < 5 {
                println!("{}", i);
                i = i + 1;
            }
        }
        "#,
        "
        0
        1
        2
        3
        4
        ",
    );
}

#[test]
fn loop_break_no_labels() {
    assert_output(
        r#"
        fn main() {
            let mut i = 0;
            while i < 5 {
                if i == 3 {
                    break;
                }
                println!("{}", i);
                i = i + 1;
            }
        }
        "#,
        "
        0
        1
        2
        ",
    );
}

#[test]
fn loop_break_same_label() {
    assert_output(
        r#"
        fn main() {
            let mut i = 0;
            'a: while i < 5 {
                if i == 3 {
                    break 'a;
                }
                println!("{}", i);
                i = i + 1;
            }
        }
        "#,
        "
        0
        1
        2
        ",
    );
}

#[test]
fn loop_break_loop_label() {
    assert_output(
        r#"
        fn main() {
            let mut i = 0;
            'a: while i < 5 {
                if i == 3 {
                    break;
                }
                println!("{}", i);
                i = i + 1;
            }
        }
        "#,
        "
        0
        1
        2
        ",
    );
}

#[test]
fn loop_break_in_condition() {
    assert_output(
        r#"
        fn main() {
            println!("{}", 1);
            'a: while break 'a {
                println!("{}", 2);
            }
            println!("{}", 3);
        }
        "#,
        "
        1
        3",
    );
}

#[test]
fn loop_break_in_condition_no_label() {
    assert_error!(
        r#"
        fn main() {
            println!("{}", 1);
            while break {
                println!("{}", 2);
            }
            println!("{}", 3);
        }
        "#,
        rustc: "`break` or `continue` with no label in the condition of a `while` loop",
        @"
    Error: `break` with no label in the condition of a `while` loop
       ╭─[ main.rs:3:11 ]
       │
     3 │     while break {
       │           ──┬──
       │             ╰──── unlabeled `break` in the condition of a `while` loop
    ───╯
    "
    );
}

#[test]
fn loop_continue_no_labels() {
    assert_output(
        r#"
        fn main() {
            let mut i = 0;
            while i < 5 {
                i = i + 1;
                if i == 3 {
                    continue;
                }
                println!("{}", i);
            }
        }
        "#,
        "
        1
        2
        4
        5
        ",
    );
}

#[test]
fn loop_continue_same_label() {
    assert_output(
        r#"
        fn main() {
            let mut i = 0;
            'a: while i < 5 {
                i = i + 1;
                if i == 3 {
                    continue 'a;
                }
                println!("{}", i);
            }
        }
        "#,
        "
        1
        2
        4
        5
        ",
    );
}

#[test]
fn loop_continue_loop_label() {
    assert_output(
        r#"
        fn main() {
            let mut i = 0;
            'a: while i < 5 {
                i = i + 1;
                if i == 3 {
                    continue;
                }
                println!("{}", i);
            }
        }
        "#,
        "
        1
        2
        4
        5
        ",
    );
}

#[test]
fn loop_continue_in_condition_no_label() {
    assert_error!(
        r#"
        fn main() {
            println!("{}", 1);
            while continue {
                println!("{}", 2);
            }
            println!("{}", 3);
        }
        "#,
        rustc: "`break` or `continue` with no label in the condition of a `while` loop",
        @"
    Error: `continue` with no label in the condition of a `while` loop
       ╭─[ main.rs:3:11 ]
       │
     3 │     while continue {
       │           ────┬───
       │               ╰───── unlabeled `continue` in the condition of a `while` loop
    ───╯
    "
    );
}

#[test]
fn loop_return() {
    assert_output(
        r#"
        fn main() {
            let mut i = 0;
            while i < 5 {
                i = i + 1;
                if i == 3 {
                    return;
                }
                println!("{}", i);
            }
        }
        "#,
        "
        1
        2
        ",
    );
}

#[test]
fn break_outside_loop() {
    assert_error!(
        r#"
        fn main() {
            break;
        }
        "#,
        rustc: fail,
        @"
    Error: `break` outside of a loop or labeled block
       ╭─[ main.rs:2:5 ]
       │
     2 │     break;
       │     ──┬──
       │       ╰──── cannot `break` outside of a loop or labeled block
    ───╯
    "
    );
}

#[test]
fn continue_outside_loop() {
    assert_error!(
        r#"
        fn main() {
            continue;
        }
        "#,
        rustc: "`continue` outside of a loop",
        @"
    Error: `continue` outside of a loop or labeled block
       ╭─[ main.rs:2:5 ]
       │
     2 │     continue;
       │     ────┬───
       │         ╰───── cannot `continue` outside of a loop or labeled block
    ───╯
    "
    );
}

#[test]
fn loop_break_wrong_label_in_labeled_loop() {
    assert_error!(
        r#"
        fn main() {
            let mut i = 0;
            'a: while i < 5 {
                if i == 3 {
                    break 'b;
                }
                println!("{}", i);
                i = i + 1;
            }
        }
        "#,
        rustc: "use of undeclared label `'b`",
        @"
    Error: `break` outside of a loop or labeled block
       ╭─[ main.rs:5:13 ]
       │
     5 │             break 'b;
       │             ────┬───
       │                 ╰───── cannot `break` outside of a loop or labeled block
    ───╯
    "
    );
}

#[test]
fn loop_break_wrong_label() {
    assert_error!(
        r#"
        fn main() {
            let mut i = 0;
            while i < 5 {
                if i == 3 {
                    break 'b;
                }
                println!("{}", i);
                i = i + 1;
            }
        }
        "#,
        rustc: "use of undeclared label `'b`",
        @"
    Error: `break` outside of a loop or labeled block
       ╭─[ main.rs:5:13 ]
       │
     5 │             break 'b;
       │             ────┬───
       │                 ╰───── cannot `break` outside of a loop or labeled block
    ───╯
    "
    );
}

#[test]
fn double_loop() {
    assert_output(
        r#"
        fn main() {
            let mut i = 0;
            while i < 2 {
                let mut j = 0_u64;
                while j < 3_u64 {
                    println!("{}", i);
                    println!("{}", j);
                    j = j + 1_u64;
                }
                i = i + 1;
            }
        }
        "#,
        "
        0
        0
        0
        1
        0
        2
        1
        0
        1
        1
        1
        2
        ",
    );
}

#[test]
fn double_loop_break_one() {
    assert_output(
        r#"
        fn main() {
            let mut i = 0;
            while i < 2 {
                let mut j = 0_u64;
                while j < 3_u64 {
                    if i == 0 && j == 1_u64 {
                        break;
                    }
                    println!("{}", i);
                    println!("{}", j);
                    j = j + 1_u64;
                }
                i = i + 1;
            }
        }
        "#,
        "
        0
        0
        1
        0
        1
        1
        1
        2
        ",
    );
}

#[test]
fn double_loop_break_one_all_labelled() {
    assert_output(
        r#"
        fn main() {
            let mut i = 0;
            'a: while i < 2 {
                let mut j = 0_u64;
                'b: while j < 3_u64 {
                    if i == 0 && j == 1_u64 {
                        break 'b;
                    }
                    println!("{}", i);
                    println!("{}", j);
                    j = j + 1_u64;
                }
                i = i + 1;
            }
        }
        "#,
        "
        0
        0
        1
        0
        1
        1
        1
        2
        ",
    );
}

#[test]
fn double_loop_break_both_all_labelled() {
    assert_output(
        r#"
        fn main() {
            let mut i = 0;
            'a: while i < 2 {
                let mut j = 0_u64;
                'b: while j < 3_u64 {
                    if i == 0 && j == 1_u64 {
                        break 'a;
                    }
                    println!("{}", i);
                    println!("{}", j);
                    j = j + 1_u64;
                }
                i = i + 1;
            }
        }
        "#,
        "
        0
        0
        ",
    );
}

#[test]
fn double_loop_break_both_one_labelled() {
    assert_output(
        r#"
        fn main() {
            let mut i = 0;
            'a: while i < 2 {
                let mut j = 0_u64;
                while j < 3_u64 {
                    if i == 0 && j == 1_u64 {
                        break 'a;
                    }
                    println!("{}", i);
                    println!("{}", j);
                    j = j + 1_u64;
                }
                i = i + 1;
            }
        }
        "#,
        "
        0
        0
        ",
    );
}

#[test]
fn double_loop_return() {
    assert_output(
        r#"
        fn main() {
            let mut i = 0;
            while i < 2 {
                let mut j = 0_u64;
                while j < 3_u64 {
                    if i == 0 && j == 1_u64 {
                        return;
                    }
                    println!("{}", i);
                    println!("{}", j);
                    j = j + 1_u64;
                }
                i = i + 1;
            }
        }
        "#,
        "
        0
        0
        ",
    );
}

#[test]
fn double_loop_break_wrong_label() {
    assert_error!(
        r#"
        fn main() {
            let mut i = 0;
            'a: while i < 2 {
                let mut j = 0_u64;
                'b: while j < 3_u64 {
                    if i == 0 && j == 1_u64 {
                        break 'c;
                    }
                    println!("{}", i);
                    println!("{}", j);
                    j = j + 1_u64;
                }
                i = i + 1;
            }
        }
        "#,
        rustc: "use of undeclared label `'c`",
        @"
    Error: `break` outside of a loop or labeled block
       ╭─[ main.rs:7:17 ]
       │
     7 │                 break 'c;
       │                 ────┬───
       │                     ╰───── cannot `break` outside of a loop or labeled block
    ───╯
    "
    );
}

#[test]
fn while_loop() {
    assert_output(
        r#"
        fn main() {
            let mut i = 0;
            while i < 3 {
                println!("{}", i);
                i = i + 1;
            }
        }
        "#,
        "
        0
        1
        2
        ",
    );
}

#[test]
fn while_loop_condition_false_at_entry() {
    assert_output(
        r#"
        fn main() {
            let mut n = 0;
            while false {
                n = n + 1;
            }
            println!("{}", n);
        }
        "#,
        "0",
    );
}

#[test]
fn while_break() {
    assert_output(
        r#"
        fn main() {
            let mut i = 0;
            while i < 10 {
                if i == 3 {
                    break;
                }
                i = i + 1;
            }
            println!("{}", i);
        }
        "#,
        "3",
    );
}

#[test]
fn while_continue() {
    assert_output(
        r#"
        fn main() {
            let mut i = 0;
            let mut n = 0;
            while i < 5 {
                i = i + 1;
                if i == 3 {
                    continue;
                }
                n = n + i;
            }
            println!("{}", n);
        }
        "#,
        "12",
    );
}

#[test]
fn while_return() {
    assert_output(
        r#"
        fn f() -> i32 {
            let mut i = 0;
            while i < 10 {
                if i == 4 {
                    return i;
                }
                i = i + 1;
            }
            99
        }
        fn main() {
            println!("{}", f());
        }
        "#,
        "4",
    );
}

#[test]
fn double_while_break_outer_label() {
    assert_output(
        r#"
        fn main() {
            let mut i = 0;
            let mut n = 0;
            'outer: while i < 10 {
                let mut j = 0;
                while j < 10 {
                    if j > 1 {
                        break 'outer;
                    }
                    n = n + 1;
                    j = j + 1;
                }
                i = i + 1;
            }
            println!("{}", i);
            println!("{}", n);
        }
        "#,
        "
        0
        2
        ",
    );
}

#[test]
fn double_while_break_inner() {
    assert_output(
        r#"
        fn main() {
            let mut i = 0;
            let mut n = 0;
            while i < 3 {
                let mut j = 0;
                while j < 10 {
                    if j > 1 {
                        break;
                    }
                    n = n + 1;
                    j = j + 1;
                }
                i = i + 1;
            }
            println!("{}", i);
            println!("{}", n);
        }
        "#,
        "
        3
        6
        ",
    );
}

#[test]
fn while_inside_loop_with_labels() {
    assert_output(
        r#"
        fn main() {
            let mut n = 0;
            'outer: loop {
                let mut j = 0;
                while j < 10 {
                    n = n + 1;
                    if n > 4 {
                        break 'outer;
                    }
                    j = j + 1;
                }
            }
            println!("{}", n);
        }
        "#,
        "5",
    );
}

#[test]
fn while_condition_type_mismatch() {
    assert_error!(
        r#"
        fn main() {
            while 1 {
                println!("{}", 1);
            }
        }
        "#,
        rustc: [
            "mismatched types",
            "expected `bool`, found integer",
        ],
        @"
    Error: type mismatch: expected `bool`, provided `{integer}`
       ╭─[ main.rs:2:11 ]
       │
     2 │     while 1 {
       │           ┬
       │           ╰── type mismatch
    ───╯
    "
    );
}

#[test]
fn while_body_disallows_non_unit_value() {
    assert_error!(
        r#"
        fn main() {
            let mut i = 0;
            while i < 1 {
                i = i + 1;
                5
            }
        }
        "#,
        rustc: [
            "mismatched types",
            "expected `()`, found integer",
        ],
        @"
    Error: type mismatch: expected `()`, provided `{integer}`
       ╭─[ main.rs:5:9 ]
       │
     5 │         5
       │         ┬
       │         ╰── type mismatch
    ───╯
    "
    );
}

#[test]
fn while_break_with_value_not_allowed() {
    assert_error!(
        r#"
        fn main() {
            let mut i = 0;
            while i < 1 {
                break 5;
            }
        }
        "#,
        rustc: "`break` with value from a `while` loop",
        @"
    Error: this loop cannot produce a value
       ╭─[ main.rs:4:9 ]
       │
     4 │         break 5;
       │         ───┬───
       │            ╰───── unexpected value
    ───╯
    "
    );
}

/// A `break` is a place a `loop` produces its value, so each one is checked against the
/// type of the loop expression -- the loop's own `resolve` only ever sees the type of its
/// body's tail expression, which for a `loop` is always `()`.
#[test]
fn loop_break_values_are_checked() {
    assert_output(
        r#"
        fn main() {
            let x: u32 = loop {
                break 5;
            };
            println!("{}", x);

            let y = loop {
                break 7u64;
            };
            println!("{}", y);

            let z = 'outer: loop {
                loop {
                    break 'outer 3;
                }
            };
            println!("{}", z);
        }
        "#,
        "
        5
        7
        3
        ",
    );
}

#[test]
fn loop_break_value_type_mismatch() {
    assert_error!(
        r#"
        fn main() {
            let x: u32 = loop {
                break true;
            };
            println!("{}", x);
        }
        "#,
        rustc: [
            "mismatched types",
            "expected `u32`, found `bool`",
        ],
        @"
    Error: type mismatch: expected `u32`, provided `bool`
       ╭─[ main.rs:3:15 ]
       │
     3 │         break true;
       │               ──┬─
       │                 ╰─── type mismatch
    ───╯
    "
    );
}

/// Two `break`s in one loop have to agree with each other.
#[test]
fn loop_break_values_must_agree() {
    assert_error!(
        r#"
        fn main() {
            let x = loop {
                if true {
                    break 1u32;
                }
                break 2u64;
            };
            println!("{}", x);
        }
        "#,
        rustc: [
            "mismatched types",
            "expected `u32`, found `u64`",
        ],
        @"
    Error: type mismatch: expected `u32`, provided `u64`
       ╭─[ main.rs:6:15 ]
       │
     6 │         break 2u64;
       │               ──┬─
       │                 ╰─── type mismatch
    ───╯
    "
    );
}

/// A `loop` whose type is annotated cannot be left by a `break` carrying nothing.
#[test]
fn loop_break_without_value_is_unit() {
    assert_error!(
        r#"
        fn main() {
            let x: u32 = loop {
                break;
            };
            println!("{}", x);
        }
        "#,
        rustc: [
            "mismatched types",
            "expected `u32`, found `()`",
        ],
        @"
    Error: type mismatch: expected `u32`, provided `()`
       ╭─[ main.rs:3:9 ]
       │
     3 │         break;
       │         ──┬──
       │           ╰──── type mismatch
    ───╯
    "
    );
}

/// A `break` carrying a value out of a `while` nested in a `loop` targets the `while`, so
/// it is still rejected for carrying one at all rather than checked against the `loop`.
#[test]
fn while_inside_loop_break_with_value_not_allowed() {
    assert_error!(
        r#"
        fn main() {
            let x: u32 = loop {
                let mut i = 0;
                while i < 3 {
                    break 1;
                }
                break i;
            };
            println!("{}", x);
        }
        "#,
        rustc: "`break` with value from a `while` loop",
        @"
    Error: this loop cannot produce a value
       ╭─[ main.rs:5:13 ]
       │
     5 │             break 1;
       │             ───┬───
       │                ╰───── unexpected value
    ───╯
    "
    );
}

/// A labeled block is the other thing a `break` can leave, and `break 'a x` produces the
/// block's value just as its tail expression does.
#[test]
fn labeled_block_break_with_value() {
    assert_output(
        r#"
        fn main() {
            let a: u32 = 'a: {
                break 'a 5;
            };
            println!("{}", a);

            let b: u32 = 'b: { 7 };
            println!("{}", b);

            // The tail is the fallback when the `break` is not taken.
            let c = 'c: {
                if a == 5 {
                    break 'c 1u32;
                }
                2u32
            };
            println!("{}", c);

            // Statements after the `break` do not run.
            let d: u32 = 'd: {
                break 'd 3;
                println!("{}", 999);
                4
            };
            println!("{}", d);

            // Out of a loop, into the labeled block around it.
            let e = 'e: {
                loop {
                    break 'e 13u32;
                }
            };
            println!("{}", e);

            // A labeled block as a statement, left early with no value.
            'f: {
                println!("{}", 20);
                break 'f;
            }
            println!("{}", 21);

            // A `break` aimed past a labeled block at the loop outside it.
            let mut n = 0;
            'g: loop {
                n += 1;
                'h: {
                    if n == 2 {
                        break 'g;
                    }
                    break 'h;
                }
            }
            println!("{}", n);
        }
        "#,
        "
        5
        7
        1
        3
        13
        20
        21
        2
        ",
    );
}

#[test]
fn labeled_block_break_value_type_mismatch() {
    assert_error!(
        r#"
        fn main() {
            let x: u32 = 'a: {
                break 'a true;
            };
            println!("{}", x);
        }
        "#,
        rustc: [
            "mismatched types",
            "expected `u32`, found `bool`",
        ],
        @"
    Error: type mismatch: expected `u32`, provided `bool`
       ╭─[ main.rs:3:18 ]
       │
     3 │         break 'a true;
       │                  ──┬─
       │                    ╰─── type mismatch
    ───╯
    "
    );
}

#[test]
fn labeled_block_break_values_must_agree() {
    assert_error!(
        r#"
        fn main() {
            let x = 'a: {
                if true {
                    break 'a 1u32;
                }
                break 'a 2u64;
            };
            println!("{}", x);
        }
        "#,
        rustc: [
            "mismatched types",
            "expected `u32`, found `u64`",
        ],
        @"
    Error: type mismatch: expected `u32`, provided `u64`
       ╭─[ main.rs:6:18 ]
       │
     6 │         break 'a 2u64;
       │                  ──┬─
       │                    ╰─── type mismatch
    ───╯
    "
    );
}

/// A `break` with no label may not leave a labeled block, nor cross one on its way to a
/// loop further out.
#[test]
fn unlabeled_break_inside_labeled_block() {
    assert_error!(
        r#"
        fn main() {
            'a: {
                break;
            }
        }
        "#,
        rustc: fail,
        @"
    Error: unlabeled `break` inside of a labeled block
       ╭─[ main.rs:3:9 ]
       │
     3 │         break;
       │         ──┬──
       │           ╰──── `break` statements that would diverge to or through a labeled block need to bear a label
    ───╯
    "
    );
}

#[test]
fn unlabeled_continue_inside_labeled_block() {
    assert_error!(
        r#"
        fn main() {
            loop {
                'a: {
                    continue;
                }
            }
        }
        "#,
        rustc: fail,
        @"
    Error: unlabeled `continue` inside of a labeled block
       ╭─[ main.rs:4:13 ]
       │
     4 │             continue;
       │             ────┬───
       │                 ╰───── `continue` statements that would diverge to or through a labeled block need to bear a label
    ───╯
    "
    );
}

/// A labeled block runs once, so there is nothing to `continue` back to.
#[test]
fn continue_pointing_to_labeled_block() {
    assert_error!(
        r#"
        fn main() {
            'a: {
                continue 'a;
            }
        }
        "#,
        rustc: fail,
        @"
    Error: `continue` pointing to a labeled block
       ╭─[ main.rs:3:9 ]
       │
     3 │         continue 'a;
       │         ─────┬─────
       │              ╰─────── labeled blocks cannot be `continue`d
    ───╯
    "
    );
}

/// What a `for` loop iterates has to implement `Iterator`: `core`'s own iterators reach
/// their `next` through specialization, which the interpreter does not support yet, so the
/// `for` tests below supply their own.
const COUNTER: &str = "\
struct Counter {
    n: u32,
}

impl Iterator for Counter {
    type Item = u32;

    fn next(&mut self) -> Option<u32> {
        if self.n == 3 {
            return None;
        }
        self.n = self.n + 1;
        Some(self.n)
    }
}

fn counter() -> Counter {
    Counter { n: 0 }
}
";

/// Run `body` as the whole of `main`, with [`COUNTER`] declared above it.
#[track_caller]
fn assert_counter_output(body: &str, stdout: &str) {
    let body: String = strip_code_block(body)
        .lines()
        .map(|line| {
            if line.is_empty() {
                "\n".to_owned()
            } else {
                format!("    {line}\n")
            }
        })
        .collect();
    assert_output(&format!("{COUNTER}\nfn main() {{\n{body}}}\n"), stdout);
}

#[test]
fn for_loop() {
    assert_counter_output(
        r#"
        for x in counter() {
            println!("{}", x);
        }
        "#,
        "
        1
        2
        3
        ",
    );
}

#[test]
fn for_loop_empty_iterator() {
    assert_counter_output(
        r#"
        println!("{}", 1);
        for x in (Counter { n: 3 }) {
            println!("{}", x);
        }
        println!("{}", 2);
        "#,
        "
        1
        2
        ",
    );
}

#[test]
fn for_loop_break() {
    assert_counter_output(
        r#"
        for x in counter() {
            if x == 3 {
                break;
            }
            println!("{}", x);
        }
        "#,
        "
        1
        2
        ",
    );
}

#[test]
fn for_loop_continue() {
    assert_counter_output(
        r#"
        for x in counter() {
            if x == 2 {
                continue;
            }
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
fn for_loop_break_same_label() {
    assert_counter_output(
        r#"
        'a: for x in counter() {
            if x == 3 {
                break 'a;
            }
            println!("{}", x);
        }
        "#,
        "
        1
        2
        ",
    );
}

/// A labeled `break` and a labeled `continue` from an inner `for` both reach the outer one.
#[test]
fn for_loop_nested_labels() {
    assert_counter_output(
        r#"
        'a: for x in counter() {
            for y in counter() {
                if y == 2 {
                    continue 'a;
                }
                if x == 3 {
                    break 'a;
                }
                println!("{}", x * 10 + y);
            }
        }
        "#,
        "
        11
        21
        ",
    );
}

/// The label a `for` loop carries is the same kind of target as any other loop's, so a
/// `break` inside it can name a `while` outside it.
#[test]
fn for_loop_inside_while_breaks_outer_label() {
    assert_counter_output(
        r#"
        let mut i = 0;
        'a: while i < 3 {
            i = i + 1;
            for y in counter() {
                if y == 2 {
                    break 'a;
                }
                println!("{}", y);
            }
        }
        println!("{}", i);
        "#,
        "
        1
        1
        ",
    );
}

#[test]
fn for_loop_destructuring_pattern() {
    assert_output(
        r#"
        struct Pairs {
            n: u32,
        }

        impl Iterator for Pairs {
            type Item = (u32, bool);

            fn next(&mut self) -> Option<(u32, bool)> {
                if self.n == 2 {
                    return None;
                }
                self.n = self.n + 1;
                Some((self.n, self.n == 1))
            }
        }

        fn main() {
            for (a, b) in (Pairs { n: 0 }) {
                println!("{}", a);
                println!("{}", b);
            }
        }
        "#,
        "
        1
        true
        2
        false
        ",
    );
}

/// In a generic function no impl can be picked, so the item type comes from the bound's
/// equality constraint instead.
#[test]
fn for_loop_over_generic_iterator() {
    assert_counter_output(
        r#"
        fn each<I: Iterator<Item = u32>>(i: I) {
            for x in i {
                println!("{}", x);
            }
        }

        each(counter());
        "#,
        "
        1
        2
        3
        ",
    );
}

/// With an `IntoIterator` bound the item type is two steps away: the loop takes its item
/// from `<I::IntoIter as Iterator>::Item`, which the trait says is `I::Item`, which the
/// bound's equality constraint says is `u32`.
#[test]
fn for_loop_over_generic_into_iterator() {
    assert_counter_output(
        r#"
        fn sum<I: IntoIterator<Item = u32>>(i: I) -> u32 {
            let mut total = 0;
            for x in i {
                total += x;
            }
            total
        }
        fn sum_refs<'a, I>(i: I) -> u32
        where
            I: IntoIterator<Item = &'a u32>,
        {
            let mut total = 0;
            for x in i {
                total += *x;
            }
            total
        }

        println!("{}", sum(counter()));
        let a = [10_u32, 20, 30];
        println!("{}", sum_refs(&a));
        println!("{}", sum_refs(a.iter()));
        "#,
        "
        6
        60
        60
        ",
    );
}

/// The same two steps, ending at another type parameter rather than a concrete type: the
/// item is `D`, so the bounds of `D` are what it can do.
#[test]
fn for_loop_over_generic_into_iterator_of_a_parameter() {
    assert_counter_output(
        r#"
        trait Double {
            fn double(&self) -> u32;
        }
        impl Double for u32 {
            fn double(&self) -> u32 {
                *self * 2
            }
        }
        fn each<D, I>(i: I)
        where
            D: Double,
            I: IntoIterator<Item = D>,
        {
            for x in i {
                println!("{}", x.double());
            }
        }

        each(counter());
        "#,
        "
        2
        4
        6
        ",
    );
}

/// Iterating an adapter in a generic function: the item type comes from
/// `<Enumerate<I> as Iterator>::Item`, a projection on a self type that contains a
/// parameter, and the tuple pattern can only bind once that resolves.
#[test]
fn for_loop_over_generic_adapter() {
    assert_counter_output(
        r#"
        fn indexed<I: Iterator<Item = u32>>(it: I) {
            for (i, x) in it.enumerate() {
                println!("{}", i);
                println!("{}", x);
            }
        }

        indexed(counter());
        "#,
        "
        0
        1
        1
        2
        2
        3
        ",
    );
}

/// The iterable is evaluated before the pattern binds anything, so it reads the outer `x`.
#[test]
fn for_loop_shadows_the_iterable() {
    assert_counter_output(
        r#"
        let x = counter();
        for x in x {
            println!("{}", x);
        }
        "#,
        "
        1
        2
        3
        ",
    );
}

/// A `for` loop always produces `()`, so a `break` leaving it has nothing to hand a value
/// to -- the same as a `while`.
#[test]
fn for_loop_break_with_value_not_allowed() {
    assert_error!(
        r#"
        struct Counter;

        impl Iterator for Counter {
            type Item = u32;

            fn next(&mut self) -> Option<u32> {
                None
            }
        }

        fn main() {
            for x in Counter {
                break 5;
            }
        }
        "#,
        rustc: "`break` with value from a `for` loop",
        @"
    Error: this loop cannot produce a value
        ╭─[ main.rs:13:9 ]
        │
     13 │         break 5;
        │         ───┬───
        │            ╰───── unexpected value
    ────╯
    "
    );
}

#[test]
fn for_loop_body_disallows_non_unit_value() {
    assert_error!(
        r#"
        struct Counter;

        impl Iterator for Counter {
            type Item = u32;

            fn next(&mut self) -> Option<u32> {
                None
            }
        }

        fn main() {
            for x in Counter {
                5
            }
        }
        "#,
        rustc: [
            "mismatched types",
            "expected `()`, found integer",
        ],
        @"
    Error: type mismatch: expected `()`, provided `{integer}`
        ╭─[ main.rs:13:9 ]
        │
     13 │         5
        │         ┬
        │         ╰── type mismatch
    ────╯
    "
    );
}

/// A pattern that cannot hold the item is caught, though as an item type nobody could infer
/// rather than as a mismatch: the pattern and the `next` call share the one variable that
/// would have to be two for the two sides to disagree. `if let Some((a, b)) = ..` on an
/// `Option<u32>` reports the same way.
#[test]
fn for_loop_pattern_type_mismatch() {
    assert_error!(
        r#"
        struct Counter;

        impl Iterator for Counter {
            type Item = u32;

            fn next(&mut self) -> Option<u32> {
                None
            }
        }

        fn main() {
            for (a, b) in Counter {
                println!("{}", a);
            }
        }
        "#,
        rustc: "mismatched types",
        @"
    Error: type mismatch: expected `u32`, provided a tuple pattern
        ╭─[ main.rs:12:9 ]
        │
     12 │     for (a, b) in Counter {
        │         ───┬──
        │            ╰──── type mismatch
    ────╯
    "
    );
}

#[test]
fn for_loop_over_non_iterator() {
    assert_error!(
        r#"
        fn main() {
            for x in 1 {
                println!("{}", x);
            }
        }
        "#,
        rustc: "`{integer}` is not an iterator",
        @"
    Error: the trait bound `i32: core::iter::traits::iterator::Iterator` is not satisfied
       ╭─[ main.rs:2:14 ]
       │
     2 │     for x in 1 {
       │              ┬
       │              ╰── trait bound not satisfied
    ───╯
    "
    );
}

/// `while let` runs its body for as long as the pattern matches.
#[test]
fn while_let() {
    assert_output(
        r#"
        fn next(n: &mut u32) -> Option<u32> {
            if *n < 3 {
                *n += 1;
                Some(*n)
            } else {
                None
            }
        }

        fn main() {
            let mut n = 0u32;
            while let Some(x) = next(&mut n) {
                println!("{}", x);
            }
            println!("{}", 100);
        }
        "#,
        "
        1
        2
        3
        100
        ",
    );
}

/// A `while` condition may be a chain: the loop ends as soon as any subcondition fails.
#[test]
fn while_let_chain() {
    assert_output(
        r#"
        fn next(n: &mut u32) -> Option<u32> {
            *n += 1;
            Some(*n)
        }

        fn main() {
            let mut n = 0u32;
            while let Some(x) = next(&mut n)
                && x < 3
            {
                println!("{}", x);
            }
            println!("{}", n + 100);
        }
        "#,
        "
        1
        2
        103
        ",
    );
}

/// `break` and `continue` in the body of a `while let` target it, with or without a label.
#[test]
fn while_let_break_and_continue() {
    assert_output(
        r#"
        fn next(n: &mut u32) -> Option<u32> {
            *n += 1;
            Some(*n)
        }

        fn main() {
            let mut n = 0u32;
            'outer: while let Some(x) = next(&mut n) {
                if x == 2 {
                    continue;
                }
                loop {
                    if x == 4 {
                        break 'outer;
                    }
                    break;
                }
                if x == 6 {
                    break;
                }
                println!("{}", x);
            }
            println!("{}", n + 100);
        }
        "#,
        "
        1
        3
        104
        ",
    );
}
