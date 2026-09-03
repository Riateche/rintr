use crate::{assert_error, runner::assert_output};

#[test]
fn basic_loop() {
    assert_output(
        r#"
        fn main() {
            let mut i = 0_u32;
            while i < 5_u32 {
                println!("{}", i);
                i = i + 1_u32;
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
            let mut i = 0_u32;
            while i < 5_u32 {
                if i == 3_u32 {
                    break;
                }
                println!("{}", i);
                i = i + 1_u32;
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
            let mut i = 0_u32;
            'a: while i < 5_u32 {
                if i == 3_u32 {
                    break 'a;
                }
                println!("{}", i);
                i = i + 1_u32;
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
            let mut i = 0_u32;
            'a: while i < 5_u32 {
                if i == 3_u32 {
                    break;
                }
                println!("{}", i);
                i = i + 1_u32;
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
            println!("{}", 1_u32);
            'a: while break 'a {
                println!("{}", 2_u32);
            }
            println!("{}", 3_u32);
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
            println!("{}", 1_u32);
            while break {
                println!("{}", 2_u32);
            }
            println!("{}", 3_u32);
        }
        "#,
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
            let mut i = 0_u32;
            while i < 5_u32 {
                i = i + 1_u32;
                if i == 3_u32 {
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
            let mut i = 0_u32;
            'a: while i < 5_u32 {
                i = i + 1_u32;
                if i == 3_u32 {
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
            let mut i = 0_u32;
            'a: while i < 5_u32 {
                i = i + 1_u32;
                if i == 3_u32 {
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
            println!("{}", 1_u32);
            while continue {
                println!("{}", 2_u32);
            }
            println!("{}", 3_u32);
        }
        "#,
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
            let mut i = 0_u32;
            while i < 5_u32 {
                i = i + 1_u32;
                if i == 3_u32 {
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
            let mut i = 0_u32;
            'a: while i < 5_u32 {
                if i == 3_u32 {
                    break 'b;
                }
                println!("{}", i);
                i = i + 1_u32;
            }
        }
        "#,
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
            let mut i = 0_u32;
            while i < 5_u32 {
                if i == 3_u32 {
                    break 'b;
                }
                println!("{}", i);
                i = i + 1_u32;
            }
        }
        "#,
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
            let mut i = 0_u32;
            while i < 2_u32 {
                let mut j = 0_u64;
                while j < 3_u64 {
                    println!("{}", i);
                    println!("{}", j);
                    j = j + 1_u64;
                }
                i = i + 1_u32;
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
            let mut i = 0_u32;
            while i < 2_u32 {
                let mut j = 0_u64;
                while j < 3_u64 {
                    if i == 0_u32 && j == 1_u64 {
                        break;
                    }
                    println!("{}", i);
                    println!("{}", j);
                    j = j + 1_u64;
                }
                i = i + 1_u32;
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
            let mut i = 0_u32;
            'a: while i < 2_u32 {
                let mut j = 0_u64;
                'b: while j < 3_u64 {
                    if i == 0_u32 && j == 1_u64 {
                        break 'b;
                    }
                    println!("{}", i);
                    println!("{}", j);
                    j = j + 1_u64;
                }
                i = i + 1_u32;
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
            let mut i = 0_u32;
            'a: while i < 2_u32 {
                let mut j = 0_u64;
                'b: while j < 3_u64 {
                    if i == 0_u32 && j == 1_u64 {
                        break 'a;
                    }
                    println!("{}", i);
                    println!("{}", j);
                    j = j + 1_u64;
                }
                i = i + 1_u32;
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
            let mut i = 0_u32;
            'a: while i < 2_u32 {
                let mut j = 0_u64;
                while j < 3_u64 {
                    if i == 0_u32 && j == 1_u64 {
                        break 'a;
                    }
                    println!("{}", i);
                    println!("{}", j);
                    j = j + 1_u64;
                }
                i = i + 1_u32;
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
            let mut i = 0_u32;
            while i < 2_u32 {
                let mut j = 0_u64;
                while j < 3_u64 {
                    if i == 0_u32 && j == 1_u64 {
                        return;
                    }
                    println!("{}", i);
                    println!("{}", j);
                    j = j + 1_u64;
                }
                i = i + 1_u32;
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
            let mut i = 0_u32;
            'a: while i < 2_u32 {
                let mut j = 0_u64;
                'b: while j < 3_u64 {
                    if i == 0_u32 && j == 1_u64 {
                        break 'c;
                    }
                    println!("{}", i);
                    println!("{}", j);
                    j = j + 1_u64;
                }
                i = i + 1_u32;
            }
        }
        "#,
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
            let mut i = 0_u32;
            while i < 3_u32 {
                println!("{}", i);
                i = i + 1_u32;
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
            let mut n = 0_u32;
            while false {
                n = n + 1_u32;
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
            let mut i = 0_u32;
            while i < 10_u32 {
                if i == 3_u32 {
                    break;
                }
                i = i + 1_u32;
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
            let mut i = 0_u32;
            let mut n = 0_u32;
            while i < 5_u32 {
                i = i + 1_u32;
                if i == 3_u32 {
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
        fn f() -> u32 {
            let mut i = 0_u32;
            while i < 10_u32 {
                if i == 4_u32 {
                    return i;
                }
                i = i + 1_u32;
            }
            99_u32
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
            let mut i = 0_u32;
            let mut n = 0_u32;
            'outer: while i < 10_u32 {
                let mut j = 0_u32;
                while j < 10_u32 {
                    if j > 1_u32 {
                        break 'outer;
                    }
                    n = n + 1_u32;
                    j = j + 1_u32;
                }
                i = i + 1_u32;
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
            let mut i = 0_u32;
            let mut n = 0_u32;
            while i < 3_u32 {
                let mut j = 0_u32;
                while j < 10_u32 {
                    if j > 1_u32 {
                        break;
                    }
                    n = n + 1_u32;
                    j = j + 1_u32;
                }
                i = i + 1_u32;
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
            let mut n = 0_u32;
            'outer: loop {
                let mut j = 0_u32;
                while j < 10_u32 {
                    n = n + 1_u32;
                    if n > 4_u32 {
                        break 'outer;
                    }
                    j = j + 1_u32;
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
            while 1_u32 {
                println!("{}", 1_u32);
            }
        }
        "#,
        @"
    Error: type mismatch: expected `bool`, provided `u32`
       ╭─[ main.rs:2:11 ]
       │
     2 │     while 1_u32 {
       │           ──┬──
       │             ╰──── type mismatch
    ───╯
    "
    );
}

#[test]
fn while_body_disallows_non_unit_value() {
    assert_error!(
        r#"
        fn main() {
            let mut i = 0_u32;
            while i < 1_u32 {
                i = i + 1_u32;
                5_u32
            }
        }
        "#,
        @"
    Error: type mismatch: expected `()`, provided `u32`
       ╭─[ main.rs:5:9 ]
       │
     5 │         5_u32
       │         ──┬──
       │           ╰──── type mismatch
    ───╯
    "
    );
}

#[test]
fn while_break_with_value_not_allowed() {
    assert_error!(
        r#"
        fn main() {
            let mut i = 0_u32;
            while i < 1_u32 {
                break 5_u32;
            }
        }
        "#,
        @"
    Error: this loop cannot produce a value
       ╭─[ main.rs:4:9 ]
       │
     4 │         break 5_u32;
       │         ─────┬─────
       │              ╰─────── unexpected value
    ───╯
    "
    );
}
