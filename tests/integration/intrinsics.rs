//! Intrinsics, reached through the `core` API that delegates to them.

use crate::{assert_error, runner::assert_output};

/// `ptr::add`, `ptr::offset` and `ptr::sub` count whole elements, passing the count
/// straight to the `offset` intrinsic, so the intrinsic is what has to scale it by the
/// pointee's size. A `u8` pointee hides that; a `u32` one does not.
#[test]
fn pointer_offset_scales_by_the_pointee_size() {
    assert_output(
        r#"
        fn main() {
            let values = [10u32, 20, 30];
            let first = &values[0] as *const u32;
            unsafe {
                println!("{}", *first.add(1));
                println!("{}", *first.add(2));
                println!("{}", *first.offset(2));
                println!("{}", *first.add(2).sub(1));
                println!("{}", first.add(1) as usize - first as usize);
            }
        }
        "#,
        "
        20
        30
        30
        20
        4
        ",
    );
}

/// The stride comes from the layout, so it is whatever the pointee happens to measure.
#[test]
fn pointer_offset_uses_the_layout_stride() {
    assert_output(
        r#"
        struct Pair {
            a: u32,
            b: u32,
        }
        fn main() {
            let values = [Pair { a: 1, b: 2 }, Pair { a: 3, b: 4 }];
            let first = &values[0] as *const Pair;
            unsafe {
                println!("{}", first.add(1) as usize - first as usize);
                println!("{}", (*first.add(1)).a);
            }
        }
        "#,
        "
        8
        3
        ",
    );
}

/// A zero-sized pointee has a stride of zero, so every offset lands on the same address.
#[test]
fn pointer_offset_with_a_zero_sized_pointee() {
    assert_output(
        r#"
        struct Nothing;
        fn main() {
            let value = Nothing;
            let pointer = &value as *const Nothing;
            unsafe {
                println!("{}", pointer.add(7) as usize == pointer as usize);
            }
        }
        "#,
        "true",
    );
}

/// Overflowing the address computation is undefined behavior, and detectable.
#[test]
fn pointer_offset_overflow() {
    assert_error!(
        r#"
        fn main() {
            let value = 1u32;
            let pointer = &value as *const u32;
            let _ = unsafe { core::intrinsics::offset(pointer, usize::MAX) };
        }
        "#,
        @"
    Error: undefined behavior: the address computation in the `offset` intrinsic overflowed
       ╭─[ main.rs:4:22 ]
       │
     4 │     let _ = unsafe { core::intrinsics::offset(pointer, usize::MAX) };
       │                      ──────────────────────┬──────────────────────
       │                                            ╰──────────────────────── undefined behavior
    ───╯
    "
    );
}
