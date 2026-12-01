//! Tests for `#[repr(..)]` validation.
//!
//! Only the rejections live here; what each accepted hint does to a layout is covered in
//! `layout.rs`. Every program has to *use* its type, because a definition -- and so its
//! `#[repr]` -- is only parsed once something asks for it.

use crate::{assert_error, runner::assert_output};

#[test]
fn align_must_be_a_power_of_two() {
    assert_error!(
        r#"
        #[repr(align(3))]
        struct S(u8);

        fn main() {
            println!("{}", core::mem::size_of::<S>());
        }
        "#,
        rustc: "invalid `repr(align)` attribute: not a power of two",
        @"
    Error: invalid `repr(align)` attribute: not a power of two
       ╭─[ main.rs:1:14 ]
       │
     1 │ #[repr(align(3))]
       │              ┬
       │              ╰── invalid `repr`
    ───╯
    "
    );
}

#[test]
fn align_must_not_be_too_large() {
    assert_error!(
        r#"
        #[repr(align(1073741824))]
        struct S(u8);

        fn main() {
            println!("{}", core::mem::size_of::<S>());
        }
        "#,
        rustc: "invalid `repr(align)` attribute: larger than 2^29",
        @"
    Error: invalid `repr(align)` attribute: larger than 2^29
       ╭─[ main.rs:1:14 ]
       │
     1 │ #[repr(align(1073741824))]
       │              ─────┬────
       │                   ╰────── invalid `repr`
    ───╯
    "
    );
}

#[test]
fn align_needs_an_argument() {
    assert_error!(
        r#"
        #[repr(align)]
        struct S(u8);

        fn main() {
            println!("{}", core::mem::size_of::<S>());
        }
        "#,
        rustc: "invalid `repr(align)` attribute: `align` needs an argument",
        @"
    Error: invalid `repr(align)` attribute: `align` needs an argument
       ╭─[ main.rs:1:8 ]
       │
     1 │ #[repr(align)]
       │        ──┬──
       │          ╰──── invalid `repr`
    ───╯
    "
    );
}

#[test]
fn align_and_packed_conflict() {
    assert_error!(
        r#"
        #[repr(align(4), packed)]
        struct S(u8);

        fn main() {
            println!("{}", core::mem::size_of::<S>());
        }
        "#,
        rustc: "type has conflicting packed and align representation hints",
        @"
    Error: type has conflicting packed and align representation hints
       ╭─[ main.rs:1:18 ]
       │
     1 │ #[repr(align(4), packed)]
       │                  ───┬──
       │                     ╰──── invalid `repr`
    ───╯
    "
    );
}

/// Written as two attributes rather than one, which is the order-independence the
/// second-hint-wins rule buys.
#[test]
fn packed_and_align_conflict() {
    assert_error!(
        r#"
        #[repr(packed)]
        #[repr(align(4))]
        struct S(u8);

        fn main() {
            println!("{}", core::mem::size_of::<S>());
        }
        "#,
        rustc: "type has conflicting packed and align representation hints",
        @"
    Error: type has conflicting packed and align representation hints
       ╭─[ main.rs:2:8 ]
       │
     2 │ #[repr(align(4))]
       │        ──┬──
       │          ╰──── invalid `repr`
    ───╯
    "
    );
}

#[test]
fn integer_hint_on_a_struct() {
    assert_error!(
        r#"
        #[repr(u8)]
        struct S(u8);

        fn main() {
            println!("{}", core::mem::size_of::<S>());
        }
        "#,
        rustc: "attribute should be applied to an enum",
        @"
    Error: attribute should be applied to an enum, not a struct
       ╭─[ main.rs:1:8 ]
       │
     1 │ #[repr(u8)]
       │        ─┬
       │         ╰── invalid `repr`
    ───╯
    "
    );
}

#[test]
fn integer_hint_on_a_union() {
    assert_error!(
        r#"
        #[repr(u8)]
        union U {
            a: u8,
        }

        fn main() {
            println!("{}", core::mem::size_of::<U>());
        }
        "#,
        rustc: "attribute should be applied to an enum",
        @"
    Error: attribute should be applied to an enum, not a union
       ╭─[ main.rs:1:8 ]
       │
     1 │ #[repr(u8)]
       │        ─┬
       │         ╰── invalid `repr`
    ───╯
    "
    );
}

#[test]
fn packed_on_an_enum() {
    assert_error!(
        r#"
        #[repr(packed)]
        enum E {
            A,
            B,
        }

        fn main() {
            println!("{}", core::mem::size_of::<E>());
        }
        "#,
        rustc: "attribute should be applied to a struct or union",
        @"
    Error: attribute should be applied to a struct or union
       ╭─[ main.rs:1:8 ]
       │
     1 │ #[repr(packed)]
       │        ───┬──
       │           ╰──── invalid `repr`
    ───╯
    "
    );
}

#[test]
fn transparent_cannot_be_combined_with_another_hint() {
    assert_error!(
        r#"
        #[repr(C, transparent)]
        struct S(u8);

        fn main() {
            println!("{}", core::mem::size_of::<S>());
        }
        "#,
        rustc: "transparent struct cannot have other repr hints",
        @"
    Error: transparent struct cannot have other repr hints
       ╭─[ main.rs:1:11 ]
       │
     1 │ #[repr(C, transparent)]
       │           ─────┬─────
       │                ╰─────── invalid `repr`
    ───╯
    "
    );
}

#[test]
fn transparent_cannot_be_combined_with_align() {
    assert_error!(
        r#"
        #[repr(transparent, align(4))]
        struct S(u8);

        fn main() {
            println!("{}", core::mem::size_of::<S>());
        }
        "#,
        rustc: "transparent struct cannot have other repr hints",
        @"
    Error: transparent struct cannot have other repr hints
       ╭─[ main.rs:1:21 ]
       │
     1 │ #[repr(transparent, align(4))]
       │                     ──┬──
       │                       ╰──── invalid `repr`
    ───╯
    "
    );
}

#[test]
fn conflicting_integer_hints() {
    assert_error!(
        r#"
        #[repr(u8, u16)]
        enum E {
            A,
        }

        fn main() {
            println!("{}", core::mem::size_of::<E>());
        }
        "#,
        rustc: "conflicting representation hints",
        @"
    Error: conflicting representation hints
       ╭─[ main.rs:1:12 ]
       │
     1 │ #[repr(u8, u16)]
       │            ─┬─
       │             ╰─── invalid `repr`
    ───╯
    "
    );
}

#[test]
fn conflicting_kind_hints() {
    assert_error!(
        r#"
        #![feature(repr_simd)]
        #[repr(C, simd)]
        struct S(u8);

        fn main() {
            println!("{}", core::mem::size_of::<S>());
        }
        "#,
        rustc: "conflicting representation hints",
        @"
    Error: conflicting representation hints
       ╭─[ main.rs:2:11 ]
       │
     2 │ #[repr(C, simd)]
       │           ──┬─
       │             ╰─── invalid `repr`
    ───╯
    "
    );
}

/// `#[repr(simd)]` parses but has no layout, and says so only when one is asked for -- the
/// `repr(simd)` types in `core` have to keep loading.
#[test]
fn repr_simd_is_unsupported() {
    assert_error!(
        r#"
        #![feature(repr_simd)]
        #[repr(simd)]
        struct S([u32; 4]);

        fn main() {
            let _s = S([1, 2, 3, 4]);
        }
        "#,
        rustc: accepts,
        @"
    Error: unsupported `#[repr(simd)]` type
       ╭─[ main.rs:6:9 ]
       │
     6 │     let _s = S([1, 2, 3, 4]);
       │         ─┬
       │          ╰── unsupported
    ───╯
    "
    );
}

/// Asserts on field values rather than on sizes, so that it says what it means -- that these
/// attributes are accepted -- whatever they later do to a layout.
#[test]
fn accepted_repr_attributes() {
    assert_output(
        r#"
        #[repr(C)]
        struct C { a: u8, b: u32 }
        #[repr(Rust)]
        struct Rust { a: u8, b: u32 }
        #[repr(transparent)]
        struct Transparent(u32);
        #[repr(packed)]
        struct Packed { a: u8, b: u32 }
        #[repr(packed(2))]
        struct PackedTwo { a: u8, b: u32 }
        #[repr(C, align(8))]
        struct Overaligned { a: u8 }
        #[repr(align(1))]
        struct Underaligned { a: u32 }
        #[repr(u8)]
        enum Tagged { A = 7 }

        fn main() {
            println!("{}", C { a: 1, b: 2 }.b);
            println!("{}", Rust { a: 1, b: 3 }.b);
            println!("{}", Transparent(4).0);
            println!("{}", { Packed { a: 1, b: 5 }.b });
            println!("{}", { PackedTwo { a: 1, b: 6 }.b });
            println!("{}", Overaligned { a: 7 }.a);
            println!("{}", Underaligned { a: 8 }.a);
            println!("{}", Tagged::A as u8);
        }
        "#,
        "
        2
        3
        4
        5
        6
        7
        8
        7
        ",
    );
}
