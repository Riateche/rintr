//! Tests for `union`.
//!
//! Three deliberate departures from `rustc` show up in the expectations here:
//!
//! * `unsafe` is not tracked at all yet, so reading a union field or binding one in a pattern
//!   needs no `unsafe` block. The tests write `unsafe` anyway.
//! * Reading a union field wider than the one that was written reports an uninitialized
//!   read, where in Rust it's undefined behavior. An aggregate
//!   writes only the bytes of the named field, so other bytes have never been initialized.
//! * Rust requires every union field to be `Copy` or wrapped in `ManuallyDrop<_>` (E0740).
//!   That is not checked yet, so a field whose type has drop glue is accepted -- and never
//!   dropped, which is what `union_fields_are_never_dropped` pins down.

use crate::{assert_error, runner::assert_output};

#[test]
fn union_type_punning() {
    assert_output(
        r#"
        union Bits {
            i: u32,
            f: f32,
        }

        fn main() {
            let b = Bits { i: 1069547520 };
            println_old!("{}", unsafe { b.f });
            let c = Bits { f: 1.5 };
            println_old!("{}", unsafe { c.i });
        }
        "#,
        "
        1.5
        1069547520
        ",
    );
}

#[test]
fn union_punning_between_signed_and_unsigned() {
    assert_output(
        r#"
        union S {
            a: u32,
            b: i32,
        }

        fn main() {
            let s = S { a: 4294967295 };
            println_old!("{}", unsafe { s.b });
        }
        "#,
        "-1",
    );
}

/// A literal writes the bytes of its one field and no others, so a wider field reads bytes
/// that were never initialized. Rust would hand back whatever they held.
#[test]
fn reading_past_the_written_union_field_is_uninitialized() {
    assert_error!(
        r#"
        union Wide {
            a: u8,
            b: u64,
        }

        fn main() {
            let w = Wide { a: 1 };
            println_old!("{}", unsafe { w.b });
        }
        "#,
        @r#"
    Error: attempt to read uninitialized memory
       ╭─[ main.rs:8:24 ]
       │
     8 │     println_old!("{}", unsafe { w.b });
       │                        ───────┬──────
       │                               ╰──────── uninitialized
    ───╯
    "#
    );
}

/// A copy or move carries the bytes' initializedness along.
#[test]
fn copying_a_union_carries_its_uninitialized_bytes() {
    assert_output(
        r#"
        union Wide {
            a: u8,
            b: u64,
        }

        fn take(w: Wide) -> u8 {
            unsafe { w.a }
        }

        fn main() {
            let w = Wide { a: 7 };
            let moved = w;
            println_old!("{}", take(moved));
        }
        "#,
        "7",
    );
}

/// Nesting does not launder it either: the struct's own field is readable, the union's
/// unwritten bytes are not.
#[test]
fn union_inside_a_struct_keeps_its_uninitialized_bytes() {
    assert_error!(
        r#"
        union Wide {
            a: u8,
            b: u64,
        }

        struct Tagged {
            wide: Wide,
            tag: u8,
        }

        fn main() {
            let t = Tagged { wide: Wide { a: 1 }, tag: 2 };
            println_old!("{}", t.tag);
            println_old!("{}", unsafe { t.wide.b });
        }
        "#,
        @r#"
    Error: attempt to read uninitialized memory
        ╭─[ main.rs:14:24 ]
        │
     14 │     println_old!("{}", unsafe { t.wide.b });
        │                        ─────────┬─────────
        │                                 ╰─────────── uninitialized
    ────╯
    "#
    );
}

#[test]
fn union_field_assignment() {
    assert_output(
        r#"
        union Bits {
            i: u32,
            f: f32,
        }

        fn main() {
            let mut b = Bits { i: 0 };
            b.f = 1.5;
            println_old!("{}", unsafe { b.i });
        }
        "#,
        "1069547520",
    );
}

/// Every field starts at offset 0, so a union is as wide as its widest field -- rounded up to
/// its alignment, which `union_size_rounds_up_to_its_alignment` in `layout.rs` covers.
#[test]
fn union_size_is_the_largest_field() {
    assert_output(
        r#"
        union Wide {
            a: u8,
            b: u64,
        }
        union Same {
            a: u32,
            b: f32,
        }

        fn main() {
            println_old!("{}", core::mem::size_of::<Wide>());
            println_old!("{}", core::mem::size_of::<Same>());
        }
        "#,
        "
        8
        4
        ",
    );
}

#[test]
fn generic_union() {
    assert_output(
        r#"
        union U<T: Copy> {
            v: T,
            n: u64,
        }

        fn main() {
            let u: U<u32> = U { v: 7 };
            println_old!("{}", unsafe { u.v });
            println_old!("{}", core::mem::size_of::<U<u32>>());
            println_old!("{}", core::mem::size_of::<U<u128>>());
        }
        "#,
        "
        7
        8
        16
        ",
    );
}

#[test]
fn generic_union_inferred_from_an_argument() {
    assert_output(
        r#"
        union U<T: Copy> {
            v: T,
            n: u64,
        }

        fn first<T: Copy>(value: T) -> U<T> {
            U { v: value }
        }

        fn main() {
            let u = first(5_u32);
            println_old!("{}", unsafe { u.v });
        }
        "#,
        "5",
    );
}

/// A bound on a union's own parameter has to be enforced, which means the union's generics
/// have to be reachable from its scope.
#[test]
fn generic_union_bound_is_checked() {
    assert_error!(
        r#"
        union U<T: Copy> {
            v: T,
            n: u64,
        }
        struct NotCopy(u32);

        fn main() {
            println_old!("{}", core::mem::size_of::<U<NotCopy>>());
        }
        "#,
        @"
    Error: the trait bound `crate::NotCopy: core::marker::Copy` is not satisfied
            ╭─[ core.rs:999:9 ]
            │
            │         const SIZE: usize = intrinsics::size_of::<Self>();
            │                             ──────────────┬──────────────
            │                                           ╰──────────────── unsatisfied trait bound
            │
            ├─[ main.rs:1:12 ]
            │
          1 │ union U<T: Copy> {
            │            ──┬─
            │              ╰─── trait bound introduced here
            │
            ├─[ core.rs:999:9 ]
            │
            │         const SIZE: usize = intrinsics::size_of::<Self>();
            │                             ──────────────┬──────────────
            │                                           ╰──────────────── trait `core::marker::Copy` is not implemented for struct `crate::NotCopy`
    ────────╯
    "
    );
}

#[test]
fn inherent_impl_on_a_union() {
    assert_output(
        r#"
        union Bits {
            i: u32,
            f: f32,
        }

        impl Bits {
            fn from_int(i: u32) -> Bits {
                Bits { i: i }
            }

            fn as_int(&self) -> u32 {
                unsafe { self.i }
            }
        }

        fn main() {
            let b = Bits::from_int(5);
            println_old!("{}", b.as_int());
        }
        "#,
        "5",
    );
}

#[test]
fn trait_impl_on_a_union() {
    assert_output(
        r#"
        trait AsBits {
            fn bits(&self) -> u32;
        }

        union Bits {
            i: u32,
            f: f32,
        }

        impl AsBits for Bits {
            fn bits(&self) -> u32 {
                unsafe { self.i }
            }
        }

        fn show<T: AsBits>(value: &T) {
            println_old!("{}", value.bits());
        }

        fn main() {
            let b = Bits { i: 9 };
            println_old!("{}", b.bits());
            show(&b);
        }
        "#,
        "
        9
        9
        ",
    );
}

/// A union takes `Copy` from its impl, like any other nominal type.
#[test]
fn copy_union_is_not_moved_by_a_call() {
    assert_output(
        r#"
        union Bits {
            i: u32,
            f: f32,
        }

        impl Clone for Bits {
            fn clone(&self) -> Bits {
                Bits { i: unsafe { self.i } }
            }
        }

        impl Copy for Bits {}

        fn take(b: Bits) -> u32 {
            unsafe { b.i }
        }

        fn main() {
            let b = Bits { i: 3 };
            println_old!("{}", take(b));
            println_old!("{}", take(b));
        }
        "#,
        "
        3
        3
        ",
    );
}

#[test]
fn union_pattern_binds_one_field() {
    assert_output(
        r#"
        union Bits {
            i: u32,
            f: f32,
        }

        fn main() {
            let b = Bits { i: 1069547520 };
            unsafe {
                let Bits { f } = b;
                println_old!("{}", f);
                match b {
                    Bits { i } => println_old!("{}", i),
                }
                let Bits { i: raw } = b;
                println_old!("{}", raw);
            }
        }
        "#,
        "
        1.5
        1069547520
        1069547520
        ",
    );
}

#[test]
fn union_drop_impl_runs() {
    assert_output(
        r#"
        union D {
            a: u32,
            b: u64,
        }

        impl Drop for D {
            fn drop(&mut self) {
                println_old!("{}", 1);
            }
        }

        fn main() {
            let d = D { a: 1 };
            println_old!("{}", 0);
        }
        "#,
        "
        0
        1
        ",
    );
}

/// Nothing knows which field is live, so no field is ever dropped -- neither when another
/// field overwrites it nor when the union goes out of scope. The union here has no `Drop`
/// impl of its own, so nothing at all should be printed but the `0`.
#[test]
fn union_fields_are_never_dropped() {
    assert_output(
        r#"
        struct S(u32);

        impl Drop for S {
            fn drop(&mut self) {
                println_old!("{}", 9);
            }
        }

        union U {
            s: S,
            n: u64,
        }

        fn main() {
            let mut u = U { s: S(1) };
            u.s = S(2);
            println_old!("{}", 0);
        }
        "#,
        "0",
    );
}

#[test]
fn union_nested_in_a_struct() {
    assert_output(
        r#"
        union Bits {
            i: u32,
            f: f32,
        }

        struct Tagged {
            bits: Bits,
            tag: u8,
        }

        fn main() {
            let t = Tagged { bits: Bits { f: 1.5 }, tag: 1 };
            println_old!("{}", unsafe { t.bits.f });
            println_old!("{}", t.tag);
        }
        "#,
        "
        1.5
        1
        ",
    );
}

#[test]
fn union_as_argument_and_return() {
    assert_output(
        r#"
        union Bits {
            i: u32,
            f: f32,
        }

        fn make(i: u32) -> Bits {
            Bits { i: i }
        }

        fn as_float(b: Bits) -> f32 {
            unsafe { b.f }
        }

        fn main() {
            println_old!("{}", as_float(make(1069547520)));
        }
        "#,
        "1.5",
    );
}

/// Rust gives a union no `Display` or `Debug`. rintr prints a placeholder rather than
/// erroring, so a struct holding a union stays printable; it never guesses which field is
/// live.
#[test]
fn union_displays_as_a_placeholder() {
    assert_output(
        r#"
        union Bits {
            i: u32,
            f: f32,
        }

        struct Tagged {
            bits: Bits,
            tag: u8,
        }

        fn main() {
            println_old!("{}", Bits { i: 1 });
            println_old!("{}", Tagged { bits: Bits { i: 1 }, tag: 2 });
        }
        "#,
        "
        Bits { .. }
        Tagged { bits: Bits { .. }, tag: 2 }
        ",
    );
}

#[test]
fn empty_union_is_rejected() {
    assert_error!(
        r#"
        union U {}

        fn main() {
            println_old!("{}", core::mem::size_of::<U>());
        }
        "#,
        @"
    Error: unions cannot have zero fields
       ╭─[ main.rs:1:7 ]
       │
     1 │ union U {}
       │       ┬
       │       ╰── no fields
    ───╯
    "
    );
}

/// Unlike a struct, whose last field may be unsized, no field of a union may be. The check
/// happens when the layout is needed, so an unused declaration is accepted.
#[test]
fn union_field_must_be_sized() {
    assert_error!(
        r#"
        union U {
            s: str,
            n: u64,
        }

        fn main() {
            println_old!("{}", core::mem::size_of::<U>());
        }
        "#,
        @"
    Error: the size for values of primitive type `str` cannot be known at compilation time
            ╭─[ core.rs:999:9 ]
            │
            │         const SIZE: usize = intrinsics::size_of::<Self>();
            │                             ──────────────┬──────────────
            │                                           ╰──────────────── no field of a union may have a dynamically sized type
    ────────╯
    "
    );
}

#[test]
fn union_literal_with_two_fields() {
    assert_error!(
        r#"
        union U {
            a: u32,
            b: f32,
        }

        fn main() {
            let u = U { a: 1, b: 2.0 };
            println_old!("{}", 1);
        }
        "#,
        @"
    Error: union expressions should have exactly one field
       ╭─[ main.rs:7:13 ]
       │
     7 │     let u = U { a: 1, b: 2.0 };
       │             ┬
       │             ╰── needs exactly one field
    ───╯
    "
    );
}

#[test]
fn union_literal_with_no_fields() {
    assert_error!(
        r#"
        union U {
            a: u32,
            b: f32,
        }

        fn main() {
            let u = U {};
            println_old!("{}", 1);
        }
        "#,
        @"
    Error: union expressions should have exactly one field
       ╭─[ main.rs:7:13 ]
       │
     7 │     let u = U {};
       │             ┬
       │             ╰── needs exactly one field
    ───╯
    "
    );
}

#[test]
fn union_literal_with_rest() {
    assert_error!(
        r#"
        union U {
            a: u32,
            b: f32,
        }

        fn main() {
            let base = U { a: 1 };
            let u = U { b: 2.0, ..base };
            println_old!("{}", 1);
        }
        "#,
        @"
    Error: functional record update syntax requires a struct
       ╭─[ main.rs:8:27 ]
       │
     8 │     let u = U { b: 2.0, ..base };
       │                           ──┬─
       │                             ╰─── not a struct
    ───╯
    "
    );
}

#[test]
fn union_literal_with_unknown_field() {
    assert_error!(
        r#"
        union U {
            a: u32,
            b: f32,
        }

        fn main() {
            let u = U { z: 1 };
            println_old!("{}", 1);
        }
        "#,
        @"
    Error: union `U` has no field named `z`
       ╭─[ main.rs:7:17 ]
       │
     7 │     let u = U { z: 1 };
       │                 ┬
       │                 ╰── no such field
    ───╯
    "
    );
}

#[test]
fn union_pattern_with_two_fields() {
    assert_error!(
        r#"
        union U {
            a: u32,
            b: f32,
        }

        fn main() {
            let u = U { a: 1 };
            let U { a, b } = u;
            println_old!("{}", 1);
        }
        "#,
        @"
    Error: union patterns should have exactly one field
       ╭─[ main.rs:8:9 ]
       │
     8 │     let U { a, b } = u;
       │         ─────┬────
       │              ╰────── needs exactly one field
    ───╯
    "
    );
}

#[test]
fn union_pattern_with_rest() {
    assert_error!(
        r#"
        union U {
            a: u32,
            b: f32,
        }

        fn main() {
            let u = U { a: 1 };
            let U { a, .. } = u;
            println_old!("{}", 1);
        }
        "#,
        @"
    Error: `..` cannot be used in union patterns
       ╭─[ main.rs:8:9 ]
       │
     8 │     let U { a, .. } = u;
       │         ─────┬─────
       │              ╰─────── not allowed here
    ───╯
    "
    );
}

#[test]
fn union_pattern_with_unknown_field() {
    assert_error!(
        r#"
        union U {
            a: u32,
            b: f32,
        }

        fn main() {
            let u = U { a: 1 };
            let U { z } = u;
            println_old!("{}", 1);
        }
        "#,
        @"
    Error: union `U` has no field `z`
       ╭─[ main.rs:8:13 ]
       │
     8 │     let U { z } = u;
       │             ┬
       │             ╰── no such field
    ───╯
    "
    );
}
