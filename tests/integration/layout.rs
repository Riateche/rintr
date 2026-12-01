//! Tests for type layout: sizes, alignments, field offsets and padding.
//!
//! `repr(Rust)` is unspecified, so these do not have to agree with `rustc` -- but the
//! algorithm is `repr(C)` for both, and every expectation here is what `rustc` gives the same
//! type with `#[repr(C)]` on it. Fields are never reordered, so
//! a `repr(Rust)` size here can exceed what `rustc` would choose.
//!
//! `offset_of!` is not supported yet, so the field offsets go through the intrinsic the macro
//! lowers to: `offset_of::<T>(variant, field)`, with variant 0 for everything but an enum.

use crate::{assert_error, runner::assert_output};

#[test]
fn primitive_alignments() {
    assert_output(
        r#"
        fn main() {
            println!("{}", core::mem::align_of::<u8>());
            println!("{}", core::mem::align_of::<u16>());
            println!("{}", core::mem::align_of::<u32>());
            println!("{}", core::mem::align_of::<u64>());
            println!("{}", core::mem::align_of::<u128>());
            println!("{}", core::mem::align_of::<usize>());
            println!("{}", core::mem::align_of::<i8>());
            println!("{}", core::mem::align_of::<i128>());
            println!("{}", core::mem::align_of::<bool>());
            println!("{}", core::mem::align_of::<char>());
            println!("{}", core::mem::align_of::<f32>());
            println!("{}", core::mem::align_of::<f64>());
        }
        "#,
        "
        1
        2
        4
        8
        16
        8
        1
        16
        1
        4
        4
        8
        ",
    );
}

/// A wide pointer is two words long but still only word-aligned, so an alignment does not
/// follow a size here the way it does for a primitive.
#[test]
fn pointer_alignments() {
    assert_output(
        r#"
        fn main() {
            println!("{}", core::mem::align_of::<&u8>());
            println!("{}", core::mem::align_of::<*const u8>());
            println!("{}", core::mem::align_of::<fn()>());
            println!("{}", core::mem::align_of::<&[u8]>());
            println!("{}", core::mem::size_of::<&[u8]>());
        }
        "#,
        "
        8
        8
        8
        8
        16
        ",
    );
}

#[test]
fn struct_fields_sit_on_their_own_alignment() {
    assert_output(
        r#"
        #![feature(core_intrinsics)]
        #[repr(C)]
        struct S {
            a: u8,
            b: u32,
            c: u8,
        }
        fn main() {
            println!("{}", core::mem::size_of::<S>());
            println!("{}", core::mem::align_of::<S>());
            println!("{}", const { core::intrinsics::offset_of::<S>(0, 0) });
            println!("{}", const { core::intrinsics::offset_of::<S>(0, 1) });
            println!("{}", const { core::intrinsics::offset_of::<S>(0, 2) });
        }
        "#,
        "
        12
        4
        0
        4
        8
        ",
    );
}

/// A struct takes the widest alignment among its fields, so a nested one carries its own
/// alignment outwards rather than just its size.
#[test]
fn struct_alignment_is_its_widest_field() {
    assert_output(
        r#"
        #![feature(core_intrinsics)]
        #[repr(C)]
        struct Inner {
            a: u8,
            b: u32,
        }
        #[repr(C)]
        struct Outer {
            a: u8,
            b: Inner,
        }
        fn main() {
            println!("{}", core::mem::size_of::<Inner>());
            println!("{}", core::mem::align_of::<Inner>());
            println!("{}", core::mem::size_of::<Outer>());
            println!("{}", core::mem::align_of::<Outer>());
            println!("{}", const { core::intrinsics::offset_of::<Outer>(0, 1) });
        }
        "#,
        "
        8
        4
        12
        4
        4
        ",
    );
}

/// Unlike C, Rust does not round a zero-sized type up to one byte.
#[test]
fn zero_sized_types() {
    assert_output(
        r#"
        struct Unit;
        struct Empty {}
        fn main() {
            println!("{}", core::mem::size_of::<Unit>());
            println!("{}", core::mem::align_of::<Unit>());
            println!("{}", core::mem::size_of::<Empty>());
            println!("{}", core::mem::size_of::<()>());
            println!("{}", core::mem::align_of::<()>());
        }
        "#,
        "
        0
        1
        0
        0
        1
        ",
    );
}

#[test]
fn tuple_layout() {
    assert_output(
        r#"
        fn main() {
            println!("{}", core::mem::size_of::<(u8, u32)>());
            println!("{}", core::mem::align_of::<(u8, u32)>());
            println!("{}", core::mem::size_of::<(u8, u128)>());
            println!("{}", core::mem::align_of::<(u8, u128)>());
            println!("{}", core::mem::size_of::<(u8, u8, u8)>());
        }
        "#,
        "
        8
        4
        32
        16
        3
        ",
    );
}

/// Every size is a multiple of its own alignment, so an array's stride is just its item size
/// and consecutive elements come out aligned without the array doing anything about it.
#[test]
fn array_alignment_matches_its_item() {
    assert_output(
        r#"
        #[repr(C)]
        struct S {
            a: u8,
            b: u32,
            c: u8,
        }
        fn main() {
            println!("{}", core::mem::size_of::<[u32; 3]>());
            println!("{}", core::mem::align_of::<[u32; 3]>());
            println!("{}", core::mem::size_of::<[S; 2]>());
            println!("{}", core::mem::align_of::<[S; 2]>());
            println!("{}", core::mem::size_of::<[u8; 0]>());
        }
        "#,
        "
        12
        4
        24
        4
        0
        ",
    );
}

/// Every field still starts at 0; what the alignment adds is the round-up at the end.
#[test]
fn union_size_rounds_up_to_its_alignment() {
    assert_output(
        r#"
        #![feature(core_intrinsics)]
        union U {
            a: [u8; 5],
            b: u32,
        }
        fn main() {
            println!("{}", core::mem::size_of::<U>());
            println!("{}", core::mem::align_of::<U>());
            println!("{}", const { core::intrinsics::offset_of::<U>(0, 0) });
            println!("{}", const { core::intrinsics::offset_of::<U>(0, 1) });
        }
        "#,
        "
        8
        4
        0
        0
        ",
    );
}

/// With `repr(C)` every variant's payload starts at the same offset, so the gap after the tag
/// answers to the widest field alignment in the whole enum -- `A`'s `u32` sits at 8 because
/// `B` holds a `u64`, not because `A` needs it there. A primitive representation alone makes
/// each variant a struct that starts with the tag, so there the `u32` follows the tag as
/// closely as its own alignment lets it.
#[test]
fn enum_payload_follows_the_padded_tag() {
    assert_output(
        r#"
        #![feature(core_intrinsics)]
        #[repr(C, u8)]
        enum Shared {
            A(u32),
            B(u64),
        }
        #[repr(u8)]
        enum Separate {
            A(u32),
            B(u64),
        }
        fn main() {
            println!("{}", core::mem::size_of::<Shared>());
            println!("{}", core::mem::align_of::<Shared>());
            println!("{}", const { core::intrinsics::offset_of::<Shared>(0, 0) });
            println!("{}", const { core::intrinsics::offset_of::<Shared>(1, 0) });
            println!("{}", core::mem::size_of::<Separate>());
            println!("{}", core::mem::align_of::<Separate>());
            println!(
                "{}",
                const { core::intrinsics::offset_of::<Separate>(0, 0) }
            );
            println!(
                "{}",
                const { core::intrinsics::offset_of::<Separate>(1, 0) }
            );
        }
        "#,
        "
        16
        8
        8
        8
        16
        8
        4
        8
        ",
    );
}

/// Without a `#[repr]` the tag is the narrowest integer holding every discriminant: signed
/// only if one of them is negative.
#[test]
fn default_tag_is_the_narrowest_that_fits() {
    assert_output(
        r#"
        enum Small {
            A,
            B,
        }
        enum Edge {
            A = 0,
            B = 255,
        }
        enum Over {
            A = 0,
            B = 256,
        }
        enum Wide {
            A = 0,
            B = 70000,
        }
        enum Negative {
            A = -1,
            B = 1,
        }
        enum NegativeWide {
            A = -200,
            B = 1,
        }
        fn main() {
            println!("{}", core::mem::size_of::<Small>());
            println!("{}", core::mem::size_of::<Edge>());
            println!("{}", core::mem::size_of::<Over>());
            println!("{}", core::mem::size_of::<Wide>());
            println!("{}", core::mem::size_of::<Negative>());
            println!("{}", core::mem::size_of::<NegativeWide>());
            println!("{}", Negative::A as i32);
            println!("{}", NegativeWide::A as i32);
        }
        "#,
        "
        1
        1
        2
        4
        1
        2
        -1
        -200
        ",
    );
}

/// A single-variant enum carries no tag, so its payload starts at 0 and it is exactly as big
/// as that payload.
#[test]
fn untagged_enum_is_its_payload() {
    assert_output(
        r#"
        #![feature(core_intrinsics)]
        enum E {
            A(u64),
        }
        fn main() {
            println!("{}", core::mem::size_of::<E>());
            println!("{}", core::mem::align_of::<E>());
            println!("{}", const { core::intrinsics::offset_of::<E>(0, 0) });
        }
        "#,
        "
        8
        8
        0
        ",
    );
}

#[test]
fn repr_align_raises_alignment() {
    assert_output(
        r#"
        #[repr(align(16))]
        struct S(u8);
        #[repr(align(8))]
        enum E {
            A(u8),
            B(u8),
        }
        #[repr(align(4))]
        union U {
            a: u8,
        }
        fn main() {
            println!("{}", core::mem::size_of::<S>());
            println!("{}", core::mem::align_of::<S>());
            println!("{}", core::mem::size_of::<E>());
            println!("{}", core::mem::align_of::<E>());
            println!("{}", core::mem::size_of::<U>());
            println!("{}", core::mem::align_of::<U>());
        }
        "#,
        "
        16
        16
        8
        8
        4
        4
        ",
    );
}

/// `#[repr(align(N))]` only ever raises, so asking for less than a type already has is a
/// no-op rather than an error -- `core`'s `Align1<T>` relies on that.
#[test]
fn repr_align_below_the_natural_alignment_is_ignored() {
    assert_output(
        r#"
        #[repr(align(1))]
        struct S(u32);
        fn main() {
            println!("{}", core::mem::size_of::<S>());
            println!("{}", core::mem::align_of::<S>());
        }
        "#,
        "
        4
        4
        ",
    );
}

#[test]
fn repr_packed_removes_padding() {
    assert_output(
        r#"
        #![feature(core_intrinsics)]
        #[repr(packed)]
        struct S {
            a: u8,
            b: u32,
        }
        fn main() {
            println!("{}", core::mem::size_of::<S>());
            println!("{}", core::mem::align_of::<S>());
            println!("{}", const { core::intrinsics::offset_of::<S>(0, 1) });
            let s = S { a: 1, b: 2 };
            println!("{}", s.a);
            println!("{}", { s.b });
        }
        "#,
        "
        5
        1
        1
        1
        2
        ",
    );
}

/// `packed(N)` caps each field's alignment at `N` rather than dropping it to 1, so the `u32`
/// lands on 2 and the struct keeps an alignment of 2.
#[test]
fn repr_packed_caps_field_alignment() {
    assert_output(
        r#"
        #![feature(core_intrinsics)]
        #[repr(C, packed(2))]
        struct S {
            a: u8,
            b: u32,
        }
        fn main() {
            println!("{}", core::mem::size_of::<S>());
            println!("{}", core::mem::align_of::<S>());
            println!("{}", const { core::intrinsics::offset_of::<S>(0, 1) });
        }
        "#,
        "
        6
        2
        2
        ",
    );
}

/// The default layout is `repr(C)` here, which is what makes one implementation enough for
/// both. `rustc` reorders the fields of the default one to make it smaller, so the sizes of
/// the two are not compared: only what the language defines is.
#[test]
fn repr_c_matches_the_default() {
    assert_output(
        r#"
        #![feature(core_intrinsics)]
        struct Default {
            a: u8,
            b: u32,
            c: u8,
        }
        #[repr(C)]
        struct Explicit {
            a: u8,
            b: u32,
            c: u8,
        }
        fn main() {
            println!("{}", core::mem::size_of::<Explicit>());
            println!(
                "{}",
                core::mem::align_of::<Default>() == core::mem::align_of::<Explicit>()
            );
            println!(
                "{}",
                const { core::intrinsics::offset_of::<Explicit>(0, 1) }
            );
        }
        "#,
        "
        12
        true
        4
        ",
    );
}

/// `repr(transparent)` needs no layout rule of its own: laying the fields out in order
/// already gives the single field's size and alignment, and a zero-sized one alongside it
/// contributes neither.
#[test]
fn repr_transparent_is_laid_out_like_its_field() {
    assert_output(
        r#"
        #[repr(transparent)]
        struct S(u64);
        fn main() {
            println!("{}", core::mem::size_of::<S>());
            println!("{}", core::mem::align_of::<S>());
        }
        "#,
        "
        8
        8
        ",
    );
}

/// A struct literal writes its fields and nothing else, so the padding between them is never
/// initialized. A union is the only way to look at it.
#[test]
fn struct_padding_is_uninitialized() {
    assert_error!(
        r#"
        #[derive(Clone, Copy)]
        struct S {
            a: u8,
            b: u32,
        }

        union Raw {
            s: S,
            bits: u64,
        }

        fn main() {
            let r = Raw {
                s: S { a: 1, b: 2 },
            };
            println!("{}", unsafe { r.bits } == 0);
        }
        "#,
        // Undefined behavior.
        rustc: { compile: ok, run: skip },
        @r#"
    Error: attempt to read uninitialized memory
        ╭─[ main.rs:16:20 ]
        │
     16 │     println!("{}", unsafe { r.bits } == 0);
        │                    ────────┬────────
        │                            ╰────────── uninitialized
    ────╯
    "#
    );
}

/// Copying a padded struct works, because a copy moves bytes without reading them and carries
/// each byte's state along. Only reading a value out of the padding fails.
#[test]
fn copying_a_padded_struct_carries_its_padding() {
    assert_output(
        r#"
        struct S {
            a: u8,
            b: u32,
        }
        fn main() {
            let x = S { a: 1, b: 2 };
            let y = x;
            println!("{}", y.a);
            println!("{}", y.b);
        }
        "#,
        "
        1
        2
        ",
    );
}

/// What the alignments are for: an interpreted pointer is a real host address, so a program
/// can see whether its own values are aligned. `Over` asks for more than the stack buffer
/// itself is aligned to, which only works because a frame is placed by address rather than by
/// offset within that buffer.
#[test]
fn local_addresses_are_aligned() {
    assert_output(
        r#"
        #[repr(align(32))]
        struct Over(u8);
        struct Padded {
            a: u8,
            b: u32,
            c: u64,
        }

        fn main() {
            let a = 0u64;
            let b = 0u128;
            let c = Over(0);
            let d = Padded { a: 1, b: 2, c: 3 };
            println!("{}", (&a as *const u64 as usize) % 8 == 0);
            println!("{}", (&b as *const u128 as usize) % 16 == 0);
            println!("{}", (&c as *const Over as usize) % 32 == 0);
            println!("{}", (&d as *const Padded as usize) % 8 == 0);
            println!("{}", (&d.b as *const u32 as usize) % 4 == 0);
            println!("{}", (&d.c as *const u64 as usize) % 8 == 0);
        }
        "#,
        "
        true
        true
        true
        true
        true
        true
        ",
    );
}

#[test]
fn const_addresses_are_aligned() {
    assert_output(
        r#"
        const K: u128 = 7;
        fn main() {
            println!("{}", (&K as *const u128 as usize) % 16 == 0);
        }
        "#,
        "true",
    );
}

/// `RawVec` passes `align_of::<T>()` to `__rust_alloc`, so this is only true once the
/// alignment is real at every step: the intrinsic, the allocator shim and the buffer behind it.
#[test]
fn heap_allocations_are_aligned() {
    assert_output(
        r#"
        extern crate alloc;

        use alloc::vec::Vec;
        fn main() {
            let mut v = Vec::new();
            v.push(1u64);
            println!("{}", (&v[0] as *const u64 as usize) % 8 == 0);
            println!("{}", v[0]);
        }
        "#,
        "
        true
        1
        ",
    );
}
