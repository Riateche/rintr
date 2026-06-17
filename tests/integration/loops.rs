use {
    crate::runner::{execute, execute_expecting_error},
    insta::assert_snapshot,
};

#[test]
fn basic_loop() {
    assert_eq!(
        execute(
            r#"
            fn main() {
                let mut i = 0_u32;
                while i < 5_u32 {
                    println!("{}", i);
                    i = i + 1_u32;
                }
            }
            "#,
        ),
        "0\n1\n2\n3\n4\n"
    );
}

#[test]
fn loop_break_no_labels() {
    assert_eq!(
        execute(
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
        ),
        "0\n1\n2\n"
    );
}

#[test]
fn loop_break_same_label() {
    assert_eq!(
        execute(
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
        ),
        "0\n1\n2\n"
    );
}

#[test]
fn loop_break_loop_label() {
    assert_eq!(
        execute(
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
        ),
        "0\n1\n2\n"
    );
}

#[test]
fn loop_break_in_condition() {
    assert_eq!(
        execute(
            r#"
            fn main() {
                println!("{}", 1_u32);
                'a: while break 'a {
                    println!("{}", 2_u32);
                }
                println!("{}", 3_u32);
            }
            "#,
        ),
        "1\n3\n"
    );
}

#[test]
fn loop_break_in_condition_no_label() {
    assert_snapshot!(execute_expecting_error(
    r#"
    fn main() {
        println!("{}", 1_u32);
        while break {
            println!("{}", 2_u32);
        }
        println!("{}", 3_u32);
    }
    "#),

    @"
    Error: `break` with no label in the condition of a `while` loop
       ╭─[ main.rs:3:11 ]
       │
     3 │     while break {
       │           ──┬──
       │             ╰──── unlabeled `break` in the condition of a `while` loop
    ───╯
    ",
    );
}

#[test]
fn loop_continue_no_labels() {
    assert_eq!(
        execute(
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
        ),
        "1\n2\n4\n5\n"
    );
}

#[test]
fn loop_continue_same_label() {
    assert_eq!(
        execute(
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
        ),
        "1\n2\n4\n5\n"
    );
}

#[test]
fn loop_continue_loop_label() {
    assert_eq!(
        execute(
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
        ),
        "1\n2\n4\n5\n"
    );
}

#[test]
fn loop_continue_in_condition_no_label() {
    assert_snapshot!(execute_expecting_error(
    r#"
    fn main() {
        println!("{}", 1_u32);
        while continue {
            println!("{}", 2_u32);
        }
        println!("{}", 3_u32);
    }
    "#),

    @"
    Error: `continue` with no label in the condition of a `while` loop
       ╭─[ main.rs:3:11 ]
       │
     3 │     while continue {
       │           ────┬───
       │               ╰───── unlabeled `continue` in the condition of a `while` loop
    ───╯
    ",
    );
}

#[test]
fn loop_return() {
    assert_eq!(
        execute(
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
        ),
        "1\n2\n"
    );
}

#[test]
fn break_outside_loop() {
    assert_snapshot!(execute_expecting_error(
    r#"
    fn main() {
        break;
    }
    "#),

    @"
    Error: `break` outside of a loop or labeled block
       ╭─[ main.rs:2:5 ]
       │
     2 │     break;
       │     ──┬──
       │       ╰──── cannot `break` outside of a loop or labeled block
    ───╯
    ",
    );
}

#[test]
fn continue_outside_loop() {
    assert_snapshot!(execute_expecting_error(
    r#"
    fn main() {
        continue;
    }
    "#),

    @"
    Error: `continue` outside of a loop or labeled block
       ╭─[ main.rs:2:5 ]
       │
     2 │     continue;
       │     ────┬───
       │         ╰───── cannot `continue` outside of a loop or labeled block
    ───╯
    ",
    );
}

#[test]
fn loop_break_wrong_label_in_labeled_loop() {
    assert_snapshot!(execute_expecting_error(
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
    "#),

    @"
    Error: `break` outside of a loop or labeled block
       ╭─[ main.rs:5:13 ]
       │
     5 │             break 'b;
       │             ────┬───
       │                 ╰───── cannot `break` outside of a loop or labeled block
    ───╯
    ",
    );
}

#[test]
fn loop_break_wrong_label() {
    assert_snapshot!(execute_expecting_error(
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
    "#),

    @"
    Error: `break` outside of a loop or labeled block
       ╭─[ main.rs:5:13 ]
       │
     5 │             break 'b;
       │             ────┬───
       │                 ╰───── cannot `break` outside of a loop or labeled block
    ───╯
    ",
    );
}

#[test]
fn double_loop() {
    assert_eq!(
        execute(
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
        ),
        "0\n0\n0\n1\n0\n2\n1\n0\n1\n1\n1\n2\n"
    );
}

#[test]
fn double_loop_break_one() {
    assert_eq!(
        execute(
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
        ),
        "0\n0\n1\n0\n1\n1\n1\n2\n"
    );
}

#[test]
fn double_loop_break_one_all_labelled() {
    assert_eq!(
        execute(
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
        ),
        "0\n0\n1\n0\n1\n1\n1\n2\n"
    );
}

#[test]
fn double_loop_break_both_all_labelled() {
    assert_eq!(
        execute(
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
        ),
        "0\n0\n"
    );
}

#[test]
fn double_loop_break_both_one_labelled() {
    assert_eq!(
        execute(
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
        ),
        "0\n0\n"
    );
}

#[test]
fn double_loop_return() {
    assert_eq!(
        execute(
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
        ),
        "0\n0\n"
    );
}

#[test]
fn double_loop_break_wrong_label() {
    assert_snapshot!(execute_expecting_error(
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
    "#),

    @"
    Error: `break` outside of a loop or labeled block
       ╭─[ main.rs:7:17 ]
       │
     7 │                 break 'c;
       │                 ────┬───
       │                     ╰───── cannot `break` outside of a loop or labeled block
    ───╯
    ");
}
