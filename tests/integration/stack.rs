use crate::{
    assert_error,
    runner::{ExecutionLimits, assert_output_with_limits},
};

/// Running out of stack bytes, with the call-depth limit left out of the way.
#[test]
fn stack_space_exhausted() {
    assert_error!(
        r#"
        fn count_down(n: u32) -> u32 {
            if n == 0 { 0 } else { count_down(n - 1) }
        }

        fn main() {
            println!("{}", count_down(1000));
        }
        "#,
        ExecutionLimits {
            stack_size: 4096,
            ..ExecutionLimits::default()
        },
        // Rintr-exclusive.
        rustc: { compile: ok, run: skip },
        @"
    Error: stack overflow
       ╭─[ main.rs:1:4 ]
       │
     1 │ fn count_down(n: u32) -> u32 {
       │    ─────┬────
       │         ╰────── stack overflow
    ───╯
    "
    );
}

/// Recursing past the call-depth limit, which guards the host stack the interpreter itself
/// recurses on. There is plenty of room left in the stack buffer here.
#[test]
fn max_call_depth_exceeded() {
    assert_error!(
        r#"
        fn count_down(n: u32) -> u32 {
            if n == 0 { 0 } else { count_down(n - 1) }
        }

        fn main() {
            println!("{}", count_down(1000));
        }
        "#,
        ExecutionLimits {
            max_call_depth: 20,
            ..ExecutionLimits::default()
        },
        // Rintr-exclusive.
        rustc: { compile: ok, run: skip },
        @"
    Error: stack overflow: maximum call depth (20) reached
       ╭─[ main.rs:1:4 ]
       │
     1 │ fn count_down(n: u32) -> u32 {
       │    ─────┬────
       │         ╰────── stack overflow
    ───╯
    "
    );
}

/// A frame's bytes are handed back when the call returns.
///
/// `big` needs around a kilobyte for its array, and the stack here is 32 KB, so two hundred
/// calls only fit if each one reuses what the previous one gave back. Before frames lived on
/// a stack they were never freed at all, and this would have run out of room.
#[test]
fn frames_are_reused() {
    assert_output_with_limits(
        r#"
        fn big(seed: u64) -> u64 {
            let buffer = [seed; 100];
            let _copy = buffer;
            seed + 1
        }

        fn main() {
            let mut total: u64 = 0;
            let mut call: u64 = 0;
            while call < 200 {
                total += big(call);
                call += 1;
            }
            println!("{}", total);
        }
        "#,
        "
        20100
        ",
        ExecutionLimits {
            stack_size: 32 * 1024,
            ..ExecutionLimits::default()
        },
    );
}
