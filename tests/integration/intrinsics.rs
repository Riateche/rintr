//! Intrinsics, reached through the `core` API that delegates to them.
//!
//! An intrinsic's own preconditions are checked by `core` before the call, and
//! `ub_checks` is on in tests, so that check fires first and reports a panic rather than
//! what the intrinsic would have said. Undefined-behavior cases therefore call
//! `core::intrinsics::*` directly, which is the only way to reach the intrinsic's own
//! diagnostic.

use crate::{
    assert_error,
    runner::{assert_output, try_execute_with_overflow_checks},
};

/// `ctpop`, `ctlz`, `cttz`, `bswap` and `bitreverse`, through the methods that delegate to
/// them. Each is defined for every integer width, so the dispatch is what is under test as
/// much as the operation.
#[test]
fn integer_bit_counting_and_reordering() {
    assert_output(
        r#"
        fn main() {
            println!("{}", 255u8.count_ones());
            println!("{}", 0x0f0fu16.count_zeros());
            println!("{}", 1u32.leading_zeros());
            println!("{}", 0u32.leading_zeros());
            println!("{}", (-1i16).leading_zeros());
            println!("{}", 8u32.trailing_zeros());
            println!("{}", 1u128.leading_zeros());
            println!("{}", 0x1234u16.swap_bytes());
            println!("{}", 1u8.reverse_bits());
            println!("{}", 0x12345678u32.swap_bytes());
        }
        "#,
        "
        8
        8
        31
        32
        0
        3
        127
        13330
        128
        2018915346
        ",
    );
}

/// The `_nonzero` variants exist so a backend can skip the zero case, which makes zero
/// undefined rather than `BITS`.
#[test]
fn ctlz_nonzero_with_zero() {
    assert_error!(
        r#"
        #![feature(core_intrinsics)]
        fn main() {
            println!("{}", unsafe { core::intrinsics::ctlz_nonzero(0u32) });
        }
        "#,
        // Undefined behavior.
        rustc: { compile: ok, run: skip },
        @r#"
    Error: undefined behavior: `ctlz_nonzero` called with zero
       ╭─[ main.rs:3:29 ]
       │
     3 │     println!("{}", unsafe { core::intrinsics::ctlz_nonzero(0u32) });
       │                             ──────────────────┬─────────────────
       │                                               ╰─────────────────── undefined behavior
    ───╯
    "#
    );
}

#[test]
fn cttz_nonzero_with_zero() {
    assert_error!(
        r#"
        #![feature(core_intrinsics)]
        fn main() {
            println!("{}", unsafe { core::intrinsics::cttz_nonzero(0u8) });
        }
        "#,
        // Undefined behavior.
        rustc: { compile: ok, run: skip },
        @r#"
    Error: undefined behavior: `cttz_nonzero` called with zero
       ╭─[ main.rs:3:29 ]
       │
     3 │     println!("{}", unsafe { core::intrinsics::cttz_nonzero(0u8) });
       │                             ─────────────────┬─────────────────
       │                                              ╰─────────────────── undefined behavior
    ───╯
    "#
    );
}

/// `wrapping_*` and `saturating_*` differ only in what they do at the edge, so they are
/// worth seeing side by side.
#[test]
fn wrapping_and_saturating_arithmetic() {
    assert_output(
        r#"
        fn main() {
            println!("{}", i32::MAX.wrapping_add(1));
            println!("{}", i32::MIN.wrapping_sub(1));
            println!("{}", 0u8.wrapping_sub(1));
            println!("{}", 16u8.wrapping_mul(16));
            println!("{}", i32::MAX.saturating_add(1));
            println!("{}", i32::MIN.saturating_sub(1));
            println!("{}", 0u8.saturating_sub(1));
            println!("{}", u128::MAX.wrapping_add(1));
        }
        "#,
        "
        -2147483648
        2147483647
        255
        0
        2147483647
        -2147483648
        0
        0
        ",
    );
}

/// `checked_*` and `overflowing_*` both ask the `*_with_overflow` intrinsics.
#[test]
fn overflow_reporting_arithmetic() {
    assert_output(
        r#"
        fn main() {
            println!("{}", 200u8.overflowing_add(100).0);
            println!("{}", 200u8.overflowing_add(100).1);
            println!("{}", 100u8.overflowing_sub(200).0);
            println!("{}", 100u8.overflowing_sub(200).1);
            println!("{}", 16u8.overflowing_mul(16).0);
            println!("{}", 0u8.checked_sub(1).is_none());
            println!("{}", 1u8.checked_sub(1).is_some());
            println!("{}", i64::MIN.overflowing_sub(1).1);
        }
        "#,
        "
        44
        true
        156
        true
        0
        true
        true
        true
        ",
    );
}

/// `rotate_left`/`rotate_right` have a body in `core`, but it reaches `unchecked_shl` and
/// `unchecked_shr` through the funnel shifts.
#[test]
fn shifts_and_rotates() {
    assert_output(
        r#"
        #![feature(core_intrinsics)]
        fn main() {
            println!("{}", 1u8.rotate_left(1));
            println!("{}", 0x80u8.rotate_right(1));
            println!("{}", 0x12345678u32.rotate_left(8));
            println!("{}", 1u32.unbounded_shl(3));
            println!("{}", 1u32.unbounded_shl(32));
            println!("{}", unsafe { core::intrinsics::unchecked_shl(1u32, 3u32) });
            println!("{}", unsafe { core::intrinsics::unchecked_shr(16u8, 2u8) });
        }
        "#,
        "
        2
        64
        878082066
        8
        0
        8
        4
        ",
    );
}

/// `div_euclid` and `next_multiple_of` reach `exact_div` and `unchecked_div`.
#[test]
fn division_intrinsics() {
    assert_output(
        r#"
        #![feature(core_intrinsics)]
        fn main() {
            println!("{}", 7u32.div_euclid(2));
            println!("{}", (-7i32).div_euclid(2));
            println!("{}", 7u32.rem_euclid(2));
            println!("{}", unsafe { core::intrinsics::exact_div(12i32, 4) });
            println!("{}", unsafe { core::intrinsics::unchecked_div(12u8, 5) });
            println!("{}", unsafe { core::intrinsics::unchecked_rem(12u8, 5) });
        }
        "#,
        "
        3
        -4
        1
        3
        2
        2
        ",
    );
}

/// `Ord::cmp` on an integer is one `three_way_compare`, whose result is an `Ordering`
/// value the intrinsic has to build out of the enum's layout.
#[test]
fn integer_three_way_compare() {
    assert_output(
        r#"
        use core::cmp::Ordering;
        fn describe(ordering: Ordering) -> &'static str {
            match ordering {
                Ordering::Less => "less",
                Ordering::Equal => "equal",
                Ordering::Greater => "greater",
            }
        }
        fn main() {
            println!("{}", describe(1.cmp(&2)));
            println!("{}", describe(2.cmp(&2)));
            println!("{}", describe(3.cmp(&2)));
            println!("{}", describe((-1i8).cmp(&1)));
            println!("{}", describe(u64::MAX.cmp(&0)));
            println!("{}", 3.max(7));
            println!("{}", 3u8.min(7));
        }
        "#,
        "
        less
        equal
        greater
        less
        greater
        7
        3
        ",
    );
}

/// `ord_impl!` writes `Ord` for `char` alongside the integers, so the same intrinsic has to
/// serve it. A `char` is ordered by code point, which is `u32` order over the same bytes.
#[test]
fn char_three_way_compare() {
    assert_output(
        r#"
        use core::cmp::Ordering;
        fn describe(ordering: Ordering) -> &'static str {
            match ordering {
                Ordering::Less => "less",
                Ordering::Equal => "equal",
                Ordering::Greater => "greater",
            }
        }
        fn main() {
            println!("{}", describe('a'.cmp(&'b')));
            println!("{}", describe('b'.cmp(&'b')));
            println!("{}", describe('c'.cmp(&'b')));
            println!("{}", 'a'.max('b'));
            println!("{}", 'a'.min('b'));
            println!("{}", 'c'.clamp('a', 'b'));
        }
        "#,
        "
        less
        equal
        greater
        b
        a
        b
        ",
    );
}

#[test]
fn unchecked_add_overflow() {
    assert_error!(
        r#"
        #![feature(core_intrinsics)]
        fn main() {
            println!("{}", unsafe { core::intrinsics::unchecked_add(255u8, 1) });
        }
        "#,
        // Undefined behavior.
        rustc: { compile: ok, run: skip },
        @r#"
    Error: undefined behavior: overflow in `unchecked_add`
       ╭─[ main.rs:3:29 ]
       │
     3 │     println!("{}", unsafe { core::intrinsics::unchecked_add(255u8, 1) });
       │                             ────────────────────┬────────────────────
       │                                                 ╰────────────────────── undefined behavior
    ───╯
    "#
    );
}

#[test]
fn unchecked_div_by_zero() {
    assert_error!(
        r#"
        #![feature(core_intrinsics)]
        fn main() {
            println!("{}", unsafe { core::intrinsics::unchecked_div(1i32, 0) });
        }
        "#,
        // Undefined behavior.
        rustc: { compile: ok, run: skip },
        @r#"
    Error: undefined behavior: division by zero or overflow in `unchecked_div`
       ╭─[ main.rs:3:29 ]
       │
     3 │     println!("{}", unsafe { core::intrinsics::unchecked_div(1i32, 0) });
       │                             ────────────────────┬───────────────────
       │                                                 ╰───────────────────── undefined behavior
    ───╯
    "#
    );
}

#[test]
fn unchecked_shl_out_of_range() {
    assert_error!(
        r#"
        #![feature(core_intrinsics)]
        fn main() {
            println!("{}", unsafe {
                core::intrinsics::unchecked_shl(1u32, 32u32)
            });
        }
        "#,
        // Undefined behavior.
        rustc: { compile: ok, run: skip },
        @"
    Error: undefined behavior: shift amount out of range in `unchecked_shl`
       ╭─[ main.rs:4:9 ]
       │
     4 │         core::intrinsics::unchecked_shl(1u32, 32u32)
       │         ──────────────────────┬─────────────────────
       │                               ╰─────────────────────── undefined behavior
    ───╯
    "
    );
}

/// `exact_div` promises the division leaves no remainder, so one is undefined behavior
/// rather than a truncated quotient.
#[test]
fn exact_div_with_a_remainder() {
    assert_error!(
        r#"
        #![feature(core_intrinsics)]
        fn main() {
            println!("{}", unsafe { core::intrinsics::exact_div(7i32, 2) });
        }
        "#,
        // Undefined behavior.
        rustc: { compile: ok, run: skip },
        @r#"
    Error: undefined behavior: inexact division in `exact_div`: 7 is not a multiple of 2
       ╭─[ main.rs:3:29 ]
       │
     3 │     println!("{}", unsafe { core::intrinsics::exact_div(7i32, 2) });
       │                             ──────────────────┬─────────────────
       │                                               ╰─────────────────── undefined behavior
    ───╯
    "#
    );
}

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
        #![feature(core_intrinsics)]
        fn main() {
            let value = 1u32;
            let pointer = &value as *const u32;
            let _ = unsafe { core::intrinsics::offset(pointer, usize::MAX) };
        }
        "#,
        // Undefined behavior.
        rustc: { compile: ok, run: skip },
        @"
    Error: undefined behavior: the address computation in the `offset` intrinsic overflowed
       ╭─[ main.rs:5:22 ]
       │
     5 │     let _ = unsafe { core::intrinsics::offset(pointer, usize::MAX) };
       │                      ──────────────────────┬──────────────────────
       │                                            ╰──────────────────────── undefined behavior
    ───╯
    "
    );
}

/// `size_of_val` reads the size out of the pointer, so a wide one answers for its pointee
/// without the address being followed. `align_of_val` does not even need that much: an
/// alignment never depends on the value, so a slice just takes its item's.
#[test]
fn size_and_align_of_val() {
    assert_output(
        r#"
        fn main() {
            let values = [1u32, 2, 3];
            let slice: &[u32] = &values;
            println!("{}", core::mem::size_of_val(&5i32));
            println!("{}", core::mem::size_of_val("abcd"));
            println!("{}", core::mem::size_of_val(slice));
            println!("{}", core::mem::size_of_val(&values));
            println!("{}", core::mem::align_of_val(&5i32));
            println!("{}", core::mem::align_of_val(slice));
        }
        "#,
        "
        4
        4
        12
        12
        4
        4
        ",
    );
}

/// `needs_drop` is `const { intrinsics::needs_drop::<T>() }`, so this also covers the
/// intrinsic being reachable from a const block.
#[test]
fn needs_drop_follows_the_drop_glue() {
    assert_output(
        r#"
        struct Plain(u32);
        struct Droppy;
        impl Drop for Droppy {
            fn drop(&mut self) {}
        }
        struct Holder {
            inner: Droppy,
        }
        fn main() {
            println!("{}", core::mem::needs_drop::<u32>());
            println!("{}", core::mem::needs_drop::<Plain>());
            println!("{}", core::mem::needs_drop::<Droppy>());
            println!("{}", core::mem::needs_drop::<Holder>());
            println!("{}", core::mem::needs_drop::<[Droppy; 2]>());
        }
        "#,
        "
        false
        false
        true
        true
        true
        ",
    );
}

#[test]
fn enum_variant_count() {
    assert_output(
        r#"
        #![feature(variant_count)]
        enum Three {
            A,
            B,
            C,
        }
        enum Empty {}
        fn main() {
            println!("{}", core::mem::variant_count::<Three>());
            println!("{}", core::mem::variant_count::<Empty>());
            println!("{}", core::mem::variant_count::<core::cmp::Ordering>());
        }
        "#,
        "
        3
        0
        3
        ",
    );
}

#[test]
fn variant_count_of_a_non_enum() {
    assert_error!(
        r#"
        #![feature(variant_count)]
        fn main() {
            println!("{}", core::mem::variant_count::<u32>());
        }
        "#,
        rustc: "the return value of `mem::variant_count` is unspecified when called with a non-enum type",
        @"
    Error: invalid monomorphization of `variant_count` intrinsic: expected an enum, found primitive type `u32`
            ╭─[ core.rs:999:9 ]
            │
            │         const { intrinsics::variant_count::<T>() }
            │                 ────────────────┬───────────────
            │                                 ╰───────────────── invalid generic argument
    ────────╯
    "
    );
}

/// `offset_of` takes the variant and field as ordinary values, which is how `rustc` lowers
/// the `offset_of!` macro -- the macro itself is not supported yet, so this calls the
/// intrinsic. Each field sits on its own alignment, and an enum's variant data follows its
/// tag, padded up to the widest field alignment in any variant.
#[test]
fn field_offsets() {
    assert_output(
        r#"
        #![feature(core_intrinsics)]
        #[repr(C)]
        struct S {
            a: u8,
            b: u32,
            c: u8,
        }
        enum E {
            A(u8),
            B(u32, u32),
        }
        fn main() {
            println!("{}", const { core::intrinsics::offset_of::<S>(0, 0) });
            println!("{}", const { core::intrinsics::offset_of::<S>(0, 1) });
            println!("{}", const { core::intrinsics::offset_of::<S>(0, 2) });
            println!("{}", core::mem::size_of::<E>());
            println!("{}", const { core::intrinsics::offset_of::<E>(1, 0) });
            println!("{}", const { core::intrinsics::offset_of::<E>(1, 1) });
        }
        "#,
        "
        0
        4
        8
        12
        4
        8
        ",
    );
}

#[test]
fn type_names() {
    // TODO: replace "crate" with actual crate name.
    assert_output(
        r#"
        struct Wrapper<T>(T);
        fn main() {
            println!("{}", core::any::type_name::<u32>());
            println!("{}", core::any::type_name::<&[u8]>());
            println!("{}", core::any::type_name::<(u8, bool)>());
            println!("{}", core::any::type_name::<str>());
            let name = core::any::type_name::<Wrapper<u8>>();
            println!("{}", &name[name.len() - 13..]);
            println!("{}", core::any::type_name::<u32>().len());
        }
        "#,
        "
        u32
        &[u8]
        (u8, bool)
        str
        ::Wrapper<u8>
        3
        ",
    );
}

#[test]
fn black_box_is_the_identity() {
    assert_output(
        r#"
        fn main() {
            println!("{}", core::hint::black_box(5));
            println!("{}", core::hint::black_box((1u8, 2u8)).1);
        }
        "#,
        "
        5
        2
        ",
    );
}

/// `forget` takes its argument by value and then does not drop it. The call site has
/// already marked the moved-from place uninitialized, so doing nothing is what leaks it --
/// note the contrast with `eaten`, an ordinary function that drops at the end of its body.
#[test]
fn forget_does_not_drop() {
    assert_output(
        r#"
        #![feature(core_intrinsics)]
        struct Loud(u8);
        impl Drop for Loud {
            fn drop(&mut self) {
                println!("{}", self.0);
            }
        }
        fn eaten<T>(_value: T) {}
        fn main() {
            core::intrinsics::forget(Loud(1));
            eaten(Loud(2));
            println!("{}", 3);
        }
        "#,
        "
        2
        3
        ",
    );
}

#[test]
fn unreachable_is_undefined() {
    assert_error!(
        r#"
        #![feature(core_intrinsics)]
        fn main() {
            unsafe { core::intrinsics::unreachable() }
        }
        "#,
        // Undefined behavior.
        rustc: { compile: ok, run: skip },
        @"
    Error: undefined behavior: entered unreachable code
       ╭─[ main.rs:3:14 ]
       │
     3 │     unsafe { core::intrinsics::unreachable() }
       │              ───────────────┬───────────────
       │                             ╰───────────────── undefined behavior
    ───╯
    "
    );
}

/// `assert_inhabited` guards `MaybeUninit::assume_init`: an uninhabited type has no value
/// to assume.
#[test]
fn assert_inhabited_rejects_an_uninhabited_type() {
    assert_error!(
        r#"
        #![feature(core_intrinsics)]
        enum Empty {}
        fn main() {
            core::intrinsics::assert_inhabited::<Empty>();
        }
        "#,
        // Undefined behavior.
        rustc: { compile: ok, run: skip },
        @"
    Error: undefined behavior: producing a value of type `crate::Empty`
       ╭─[ main.rs:4:5 ]
       │
     4 │     core::intrinsics::assert_inhabited::<Empty>();
       │     ──────────────────────┬──────────────────────
       │                           ╰──────────────────────── uninhabited type
    ───╯
    "
    );
}

/// `ptr::copy_nonoverlapping` and `ptr::write_bytes`, which `core` builds `copy_from_slice`
/// and the rest of its bulk-memory API on.
#[test]
fn bulk_copy_and_fill() {
    assert_output(
        r#"
        fn main() {
            let source = [1u8, 2, 3, 4];
            let mut destination = [0u8; 4];
            unsafe {
                core::ptr::copy_nonoverlapping(&source[0] as *const u8, &mut destination[0] as *mut u8, 3);
            }
            println!("{}", destination[0]);
            println!("{}", destination[2]);
            println!("{}", destination[3]);

            let mut values = [1u32, 2, 3];
            unsafe {
                core::ptr::write_bytes(&mut values[0] as *mut u32, 0, 2);
            }
            println!("{}", values[0]);
            println!("{}", values[2]);

            let mut copied = [0u8; 4];
            copied.copy_from_slice(&source);
            println!("{}", copied[3]);
        }
        "#,
        "
        1
        3
        0
        0
        3
        4
        ",
    );
}

/// `copy` is `memmove`: the ranges may overlap, and shifting a run of elements up by one
/// has to read each before it is written over.
#[test]
fn overlapping_copy_shifts_correctly() {
    assert_output(
        r#"
        fn main() {
            let mut values = [1u8, 2, 3, 4, 5];
            let first = &mut values[0] as *mut u8;
            unsafe {
                core::ptr::copy(first, first.add(1), 4);
            }
            println!("{}", values[0]);
            println!("{}", values[1]);
            println!("{}", values[2]);
            println!("{}", values[4]);
        }
        "#,
        "
        1
        1
        2
        4
        ",
    );
}

#[test]
fn read_and_write_through_a_pointer() {
    assert_output(
        r#"
        fn main() {
            let mut value = 7u32;
            let pointer = &mut value as *mut u32;
            unsafe {
                println!("{}", core::ptr::read(pointer));
                core::ptr::write(pointer, 9);
                println!("{}", core::ptr::read(pointer));
            }
            println!("{}", value);
        }
        "#,
        "
        7
        9
        9
        ",
    );
}

/// `copy_nonoverlapping` promises the ranges are disjoint, and that promise is checkable
/// here. Called through `core::ptr`, its own precondition check would report first, so this
/// reaches the intrinsic directly.
#[test]
fn copy_nonoverlapping_with_overlapping_ranges() {
    assert_error!(
        r#"
        fn main() {
            let mut values = [1u8, 2, 3, 4];
            let first = &mut values[0] as *mut u8;
            unsafe {
                core::intrinsics::copy_nonoverlapping(first as *const u8, first.add(1), 3);
            }
        }
        "#,
        // Undefined behavior.
        rustc: { compile: ok, run: skip },
        @"
    Error: undefined behavior: the two ranges given to `copy_nonoverlapping` overlap
       ╭─[ main.rs:5:9 ]
       │
     5 │         core::intrinsics::copy_nonoverlapping(first as *const u8, first.add(1), 3);
       │         ─────────────────────────────────────┬────────────────────────────────────
       │                                              ╰────────────────────────────────────── undefined behavior
    ───╯
    "
    );
}

/// A byte count that overflows cannot describe one allocation, so it is undefined rather
/// than wrapping to a short write.
#[test]
fn write_bytes_with_an_overflowing_count() {
    assert_error!(
        r#"
        fn main() {
            let mut values = [1u32, 2];
            let first = &mut values[0] as *mut u32;
            unsafe {
                core::intrinsics::write_bytes(first, 0, usize::MAX);
            }
        }
        "#,
        // Undefined behavior.
        rustc: { compile: ok, run: skip },
        @"
    Error: undefined behavior: the byte count of `write_bytes` overflowed
       ╭─[ main.rs:5:9 ]
       │
     5 │         core::intrinsics::write_bytes(first, 0, usize::MAX);
       │         ─────────────────────────┬─────────────────────────
       │                                  ╰─────────────────────────── undefined behavior
    ───╯
    "
    );
}

/// Volatile is not a distinction this interpreter can make, so the `volatile_` spellings
/// are the plain operations -- note that the copy pair take their pointers the other way
/// round, destination first.
#[test]
fn volatile_access_is_plain_access() {
    assert_output(
        r#"
        #![feature(core_intrinsics)]
        fn main() {
            let source = [1u8, 2, 3];
            let mut destination = [0u8; 3];
            unsafe {
                core::intrinsics::volatile_copy_nonoverlapping_memory(
                    &mut destination[0] as *mut u8,
                    &source[0] as *const u8,
                    3,
                );
                println!("{}", destination[2]);

                let mut value = 0u32;
                core::intrinsics::volatile_store(&mut value as *mut u32, 5);
                println!("{}", core::intrinsics::volatile_load(&value as *const u32));
                core::intrinsics::volatile_set_memory(&mut value as *mut u32, 0, 1);
                println!("{}", value);
            }
        }
        "#,
        "
        3
        5
        0
        ",
    );
}

/// `compare_bytes` is `memcmp`. `core` reaches it through the specialized `SliceOrd` and
/// `SlicePartialEq` traits, whose items do not resolve to an implementation yet, so
/// comparing two slices or two `str`s is still out -- this calls the intrinsic.
#[test]
fn compare_bytes_orders_lexicographically() {
    assert_output(
        r#"
        #![feature(core_intrinsics)]
        use core::intrinsics::compare_bytes;
        fn main() {
            let lower = [1u8, 2, 3];
            let higher = [1u8, 2, 4];
            unsafe {
                println!("{}", compare_bytes(&lower[0], &higher[0], 3));
                println!("{}", compare_bytes(&higher[0], &lower[0], 3));
                println!("{}", compare_bytes(&lower[0], &lower[0], 3));
                println!("{}", compare_bytes(&lower[0], &higher[0], 2));
                println!("{}", compare_bytes(&lower[0], &higher[0], 0));
            }
        }
        "#,
        "
        -1
        1
        0
        0
        0
        ",
    );
}

/// `raw_eq` compares two values of one type byte for byte, which is what a `derive`d
/// `PartialEq` on a `BytewiseEq` type comes down to. `Pair` is padding-free on purpose --
/// `BytewiseEq` is only derived for types that are, and
/// `raw_eq_on_a_padded_struct_reads_its_padding` covers the other case.
#[test]
fn raw_eq_compares_whole_values() {
    assert_output(
        r#"
        #![feature(core_intrinsics)]
        struct Pair {
            a: u32,
            b: u32,
        }
        fn main() {
            let x = Pair { a: 1, b: 2 };
            let same = Pair { a: 1, b: 2 };
            let different = Pair { a: 1, b: 3 };
            unsafe {
                println!("{}", core::intrinsics::raw_eq(&x, &same));
                println!("{}", core::intrinsics::raw_eq(&x, &different));
                println!("{}", core::intrinsics::raw_eq(&x, &x));
            }
        }
        "#,
        "
        true
        false
        true
        ",
    );
}

/// Rust calls `raw_eq` undefined on a type with padding. Here the padding is simply never
/// initialized, so the comparison reports a failed read instead -- which is the more useful
/// of the two answers, and the reason nothing has to detect padding to stay sound.
#[test]
fn raw_eq_on_a_padded_struct_reads_its_padding() {
    assert_error!(
        r#"
        #![feature(core_intrinsics)]
        struct Pair {
            a: u8,
            b: u32,
        }
        fn main() {
            let x = Pair { a: 1, b: 2 };
            let same = Pair { a: 1, b: 2 };
            unsafe {
                println!("{}", core::intrinsics::raw_eq(&x, &same));
            }
        }
        "#,
        // Undefined behavior.
        rustc: { compile: ok, run: skip },
        @r#"
    Error: attempt to read uninitialized memory
        ╭─[ main.rs:10:9 ]
        │
     10 │         println!("{}", core::intrinsics::raw_eq(&x, &same));
        │         ───┬───
        │            ╰───── uninitialized
    ────╯
    "#
    );
}

/// Every intrinsic taking a pointer and a count requires the whole range to be inside one
/// allocation, so an address in no allocation at all is undefined behavior -- and is one of
/// the two cases this memory model can actually tell.
#[test]
fn access_outside_any_allocation() {
    assert_error!(
        r#"
        #![feature(core_intrinsics)]
        fn main() {
            let bogus = 1usize as *const u8;
            unsafe {
                println!("{}", core::intrinsics::compare_bytes(bogus, bogus, 4));
            }
        }
        "#,
        // Undefined behavior.
        rustc: { compile: ok, run: skip },
        @r#"
    Error: undefined behavior: `compare_bytes` accessed 4 bytes at 0x1, which is not inside one allocation
       ╭─[ main.rs:5:9 ]
       │
     5 │         println!("{}", core::intrinsics::compare_bytes(bogus, bogus, 4));
       │         ───┬───
       │            ╰───── undefined behavior
    ───╯
    "#
    );
}

/// `arith_offset` backs `ptr::wrapping_add`, `wrapping_sub` and `wrapping_offset`. It
/// scales by the pointee size like `offset` does, but wraps instead of reporting an
/// out-of-range address: only dereferencing the result would be undefined.
#[test]
fn wrapping_pointer_arithmetic() {
    assert_output(
        r#"
        fn main() {
            let values = [1u32, 2, 3];
            let base = &values[0] as *const u32;
            let moved = base.wrapping_add(2);
            println!("{}", moved as usize - base as usize);
            println!("{}", unsafe { *moved });
            println!("{}", moved.wrapping_sub(2) as usize == base as usize);
            println!("{}", base.wrapping_offset(1) as usize - base as usize);
            println!(
                "{}",
                base.wrapping_add(1).wrapping_offset(-1) as usize == base as usize
            );
        }
        "#,
        "
        8
        3
        true
        4
        true
        ",
    );
}

/// `ptr_offset_from` and its unsigned form answer in whole elements, which is what gives a
/// slice iterator its length. `ptr::offset_from` reaches them through a precondition check
/// that compares two raw pointers, so it only runs now that pointer comparison does.
#[test]
fn pointer_distance_in_elements() {
    assert_output(
        r#"
        #![feature(core_intrinsics)]
        use core::intrinsics::{ptr_offset_from, ptr_offset_from_unsigned};
        fn main() {
            let values = [1u32, 2, 3, 4];
            let base = &values[0] as *const u32;
            unsafe {
                let third = base.add(2);
                println!("{}", ptr_offset_from(third, base));
                println!("{}", ptr_offset_from(base, third));
                println!("{}", ptr_offset_from(base, base));
                println!("{}", ptr_offset_from_unsigned(third, base));
                println!("{}", third.offset_from(base));
            }
        }
        "#,
        "
        2
        -2
        0
        2
        2
        ",
    );
}

/// A distance that is not a whole number of elements cannot be one, so it is undefined
/// rather than truncated.
#[test]
fn pointer_distance_that_is_not_a_whole_element() {
    assert_error!(
        r#"
        #![feature(core_intrinsics)]
        fn main() {
            let values = [1u32, 2];
            let base = &values[0] as *const u32;
            unsafe {
                let shifted = (base as *const u8).add(1) as *const u32;
                println!("{}", core::intrinsics::ptr_offset_from(shifted, base));
            }
        }
        "#,
        // Undefined behavior.
        rustc: { compile: ok, run: skip },
        @r#"
    Error: undefined behavior: the 1-byte distance given to `ptr_offset_from` is not a multiple of the 4-byte size of `u32`
       ╭─[ main.rs:7:9 ]
       │
     7 │         println!("{}", core::intrinsics::ptr_offset_from(shifted, base));
       │         ───┬───
       │            ╰───── undefined behavior
    ───╯
    "#
    );
}

#[test]
fn pointer_distance_before_the_base() {
    assert_error!(
        r#"
        #![feature(core_intrinsics)]
        fn main() {
            let values = [1u32, 2, 3];
            let base = &values[0] as *const u32;
            unsafe {
                let third = base.add(2);
                println!(
                    "{}",
                    core::intrinsics::ptr_offset_from_unsigned(base, third)
                );
            }
        }
        "#,
        // Undefined behavior.
        rustc: { compile: ok, run: skip },
        @"
    Error: undefined behavior: `ptr_offset_from_unsigned` was given a pointer before its base
       ╭─[ main.rs:7:9 ]
       │
     7 │         println!(
       │         ───┬───
       │            ╰───── undefined behavior
    ───╯
    "
    );
}

/// The public wrappers assert against a zero-sized pointee before calling, so reaching the
/// intrinsic with one means there is nothing a distance in elements could mean.
#[test]
fn pointer_distance_for_a_zero_sized_type() {
    assert_error!(
        r#"
        #![feature(core_intrinsics)]
        struct Nothing;
        fn main() {
            let value = Nothing;
            let pointer = &value as *const Nothing;
            unsafe {
                println!("{}", core::intrinsics::ptr_offset_from(pointer, pointer));
            }
        }
        "#,
        // Undefined behavior.
        rustc: { compile: ok, run: skip },
        @r#"
    Error: undefined behavior: `ptr_offset_from` on the zero-sized type `crate::Nothing`
       ╭─[ main.rs:7:9 ]
       │
     7 │         println!("{}", core::intrinsics::ptr_offset_from(pointer, pointer));
       │         ───┬───
       │            ╰───── undefined behavior
    ───╯
    "#
    );
}

/// `ptr_mask` keeps the masked bits of an address.
#[test]
fn pointer_masking() {
    assert_output(
        r#"
        #![feature(core_intrinsics)]
        fn main() {
            let value = 0u32;
            let pointer = &value as *const u32;
            println!(
                "{}",
                core::intrinsics::ptr_mask(pointer, usize::MAX) as usize == pointer as usize
            );
            println!("{}", core::intrinsics::ptr_mask(pointer, 0) as usize);
        }
        "#,
        "
        true
        0
        ",
    );
}

/// `slice_get_unchecked` is what `<usize as SliceIndex<[T]>>` is built on, so it backs
/// `slice::get` and `slice::get_unchecked`. Neither is reachable yet: the intrinsic's `T`
/// appears only inside the bound `ItemPtr: ChangePointee<[T], Pointee = T>`, and inferring
/// it means solving that backwards from the slice pointer type, which inference cannot do.
/// Spelling all three arguments out is what gets past that.
///
/// `ItemPtr` is a thin pointer or a reference, and the intrinsic treats them alike -- both
/// are one address, and `ItemPtr` type only changes what may be done with the result.
#[test]
fn slice_element_pointer() {
    assert_output(
        r#"
        #![feature(core_intrinsics)]
        use core::intrinsics::slice_get_unchecked;
        fn main() {
            let values = [10u32, 20, 30];
            let slice: &[u32] = &values;
            // `rustc` wants the index in a variable when the intrinsic is called directly.
            let (first, second, third) = (0, 1, 2);
            unsafe {
                println!(
                    "{}",
                    *slice_get_unchecked::<*const u32, *const [u32], u32>(slice, first)
                );
                println!(
                    "{}",
                    *slice_get_unchecked::<*const u32, *const [u32], u32>(slice, third)
                );
                let item: &u32 = slice_get_unchecked::<&u32, &[u32], u32>(slice, second);
                println!("{}", *item);
            }
        }
        "#,
        "
        10
        30
        20
        ",
    );
}

/// An out-of-range index is what the `unchecked` licenses a backend to skip checking. The
/// length travels in the wide pointer.
#[test]
fn slice_element_pointer_out_of_range() {
    assert_error!(
        r#"
        #![feature(core_intrinsics)]
        use core::intrinsics::slice_get_unchecked;
        fn main() {
            let values = [10u32, 20, 30];
            let (slice, index): (&[u32], usize) = (&values, 7);
            unsafe {
                println!(
                    "{}",
                    *slice_get_unchecked::<*const u32, *const [u32], u32>(slice, index)
                );
            }
        }
        "#,
        // Undefined behavior.
        rustc: { compile: ok, run: skip },
        @"
    Error: undefined behavior: `slice_get_unchecked` was given index 7 for a slice of length 3
       ╭─[ main.rs:9:14 ]
       │
     9 │             *slice_get_unchecked::<*const u32, *const [u32], u32>(slice, index)
       │              ─────────────────────────────────┬────────────────────────────────
       │                                               ╰────────────────────────────────── undefined behavior
    ───╯
    "
    );
}

/// `overflow_checks` reports how the program being run was configured, the way `ub_checks`
/// does. Left to its own source it answers `true` always: it is written as
/// `cfg!(debug_assertions)`, which was already resolved when `core` was bundled, so it would
/// answer for the bundler instead. `core::range`'s iterators are the only thing in `core`
/// that consult it, choosing between a checked step and one that panics on overflow.
#[test]
fn overflow_checks_reports_the_configuration() {
    let code = r#"
        #![feature(core_intrinsics)]
        fn main() {
            println!("{}", core::intrinsics::overflow_checks());
        }
        "#;
    for enabled in [true, false] {
        let stdout =
            try_execute_with_overflow_checks(code, enabled, &[]).expect("execution failed");
        assert_eq!(stdout, format!("{enabled}\n"));
    }
}

/// `mem::replace` reads and writes through the same `&mut` with `read_via_copy` and
/// `write_via_move`; `swap` and `take` are built on it.
#[test]
fn mem_replace_swap_take() {
    assert_output(
        r#"
        fn main() {
            let mut x = 5u32;
            println!("{}", core::mem::replace(&mut x, 6));
            println!("{}", x);
            let mut p = 1u8;
            let mut q = 2u8;
            core::mem::swap(&mut p, &mut q);
            println!("{}", p);
            println!("{}", q);
            let mut t = 3u16;
            println!("{}", core::mem::take(&mut t));
            println!("{}", t);
        }
        "#,
        "
        5
        6
        2
        1
        3
        0
        ",
    );
}
