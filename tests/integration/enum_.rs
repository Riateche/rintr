use crate::{assert_error, runner::assert_output};

#[test]
fn enum_print() {
    assert_output(
        r#"
        #[derive(Debug)]
        enum Operator {
            Add,
            Subtract,
        }

        fn main() {
            let operator = Operator::Add;
            println!("{:?}", operator);
        }
        "#,
        "Add",
    );
}

#[test]
fn enum_fields_print() {
    assert_output(
        r#"
        #[derive(Debug)]
        enum Operator {
            Add,
            Sub(u32),
            Mul(i32, i32),
            Div {
                a: u64,
                b: bool,
            },
        }

        fn main() {
            println!("{:?}", Operator::Add);
            println!("{:?}", Operator::Sub(1));
            println!("{:?}", Operator::Mul(1_i32, 2_i32));
            println!("{:?}", Operator::Div { a: 13_u64, b: true });
        }
        "#,
        "
        Add
        Sub(1)
        Mul(1, 2)
        Div { a: 13, b: true }
        ",
    );
}

#[test]
fn enum_pattern_matching() {
    assert_output(
        r#"
        enum Operator {
            Add,
            Subtract,
        }

        fn main() {
            let operator = Operator::Add;
            let one = 1;
            let two = 2;

            // Picking the right branch?
            match operator {
                Operator::Subtract => println!("{}", two),
                Operator::Add => println!("{}", one),
            }

            match operator {
                _ => println!("{}", two),
                Operator::Subtract => println!("{}", one),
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
fn enum_const() {
    assert_output(
        r#"
        #[derive(Debug)]
        enum Operator {
            Add,
            Subtract,
        }

        impl Operator {
            const X: u32 = 1;
            const Y: Operator = Operator::Add;
        }

        fn main() {
            let operator = Operator::Y;
            let one = Operator::X;
            println!("{}", one);
            println!("{:?}", operator);
        }
        "#,
        "
        1
        Add
        ",
    );
}

#[test]
fn enum_const_is_not_method() {
    assert_error!(
        r#"
        enum Operator {
            Add,
            Subtract,
        }

        impl Operator {
            const X: u32 = 1;
        }

        fn main() {
            println!("{}", Operator::Add.X());
        }
        "#,
        rustc: "no method named `X` found for enum `Operator` in the current scope",
        @r#"
    Error: no method `X` found for enum `crate::Operator` in the current scope
        ╭─[ main.rs:11:34 ]
        │
     11 │     println!("{}", Operator::Add.X());
        │                                  ┬
        │                                  ╰── unresolved name
        │
        ├─[ main.rs:11:34 ]
        │
      7 │     const X: u32 = 1;
        │           ┬
        │           ╰── const `X` is unavailable: this is not a method
    ────╯
    "#
    );
}

#[test]
fn enum_discriminants() {
    // Discriminants are analyzed and evaluated like consts, so they can name other
    // consts and do arithmetic. Casting the variant is what makes the computed value
    // observable; [`crate::casts`] covers the cast itself.
    assert_output(
        r#"
        const BASE: isize = 10;
        #[derive(Debug)]
        enum E {
            A = 5,
            B,
            C = BASE,
            D = 2 + 5,
        }
        fn main() {
            println!("{:?}", E::A);
            println!("{:?}", E::C);
            println!("{:?}", E::D);
            println!("{}", E::A as isize);
            println!("{}", E::B as isize);
            println!("{}", E::C as isize);
            println!("{}", E::D as isize);
        }
        "#,
        "
        A
        C
        D
        5
        6
        10
        7
        ",
    );
}

#[test]
fn enum_discriminant_type_mismatch() {
    assert_error!(
        r#"
        enum E {
            A = true,
        }
        fn main() {
            let e = E::A;
        }
        "#,
        rustc: [
            "mismatched types",
            "expected `isize`, found `bool`",
        ],
        @"
    Error: type mismatch: expected `isize`, provided `bool`
       ╭─[ main.rs:2:9 ]
       │
     2 │     A = true,
       │         ──┬─
       │           ╰─── type mismatch
    ───╯
    "
    );
}

#[test]
fn enum_discriminant_conflict() {
    assert_error!(
        r#"
        const BASE: isize = 10;
        enum E {
            A = 5,
            B,
            C = BASE,
            D = 2 + 3,
        }
        fn main() {
            let e = E::A;
        }
        "#,
        rustc: "discriminant value `5` assigned more than once",
        @"
    Error: discriminant value `5` assigned more than once
       ╭─[ main.rs:6:5 ]
       │
     6 │     D = 2 + 3,
       │     ────┬────
       │         ╰────── discriminants must be unique
    ───╯
    "
    );
}

// `#[repr]` sets the discriminant's integer type, which decides the enum's size. Layout
// alone is not enough to pin this down -- reading and writing stay self-consistent whatever
// the discriminant width -- so these assert on `size_of` instead. Without a `#[repr]` the
// tag is the narrowest integer that holds every discriminant, so `#[repr(u8)]` asks for what
// two variants get anyway; `#[repr(u64)]` both widens the tag and raises the enum's
// alignment to 8, which is what rounds a `u8` payload at offset 8 up to 16 bytes.
#[test]
fn enum_repr_changes_size() {
    assert_output(
        r#"
        enum Untagged {
            A(u8),
            B(u8),
        }
        #[repr(u8)]
        enum Narrow {
            A(u8),
            B(u8),
        }
        #[repr(u64)]
        enum Wide {
            A(u8),
            B(u8),
        }

        fn main() {
            println!("{}", core::mem::size_of::<Untagged>());
            println!("{}", core::mem::size_of::<Narrow>());
            println!("{}", core::mem::size_of::<Wide>());
        }
        "#,
        "
        2
        2
        16
        ",
    );
}

// A single-variant enum with no `#[repr]` carries no discriminant at all, so it is exactly
// as big as its payload; `#[repr]` puts one back.
#[test]
fn single_variant_enum_has_no_discriminant() {
    assert_output(
        r#"
        enum Bare {
            A(u8),
        }
        #[repr(u8)]
        enum Tagged {
            A(u8),
        }
        enum Empty {
            A,
        }

        fn main() {
            println!("{}", core::mem::size_of::<Bare>());
            println!("{}", core::mem::size_of::<Tagged>());
            println!("{}", core::mem::size_of::<Empty>());
        }
        "#,
        "
        1
        2
        0
        ",
    );
}

// `#[repr]` sets the discriminant's integer type, which decides the enum's size and the
// offset of every payload field, so it is observable through construction and matching.
#[test]
fn enum_repr_u8() {
    assert_output(
        r#"
        #[repr(u8)]
        #[derive(Debug)]
        enum E {
            A(u32),
            B(u64),
        }

        fn main() {
            let a = E::A(7);
            let b = E::B(8);
            println!("{:?}", &a);
            println!("{:?}", &b);
            match a {
                E::A(v) => println!("{}", v),
                E::B(w) => println!("{}", w),
            }
            match b {
                E::A(v) => println!("{}", v),
                E::B(w) => println!("{}", w),
            }
        }
        "#,
        "
        A(7)
        B(8)
        7
        8
        ",
    );
}

#[test]
fn enum_repr_u64_widens_the_discriminant() {
    assert_output(
        r#"
        #[repr(u64)]
        enum E {
            A(u8),
            B(u8),
        }

        fn main() {
            let a = E::A(1);
            let b = E::B(2);
            match a {
                E::A(v) => println!("{}", v),
                E::B(v) => println!("{}", v),
            }
            match b {
                E::A(v) => println!("{}", v),
                E::B(v) => println!("{}", v),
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
fn enum_repr_i32_with_explicit_discriminants() {
    assert_output(
        r#"
        #[repr(i32)]
        #[derive(Debug)]
        enum E {
            A = 5,
            B = 6,
        }

        fn main() {
            let e = E::B;
            println!("{:?}", E::A);
            println!("{:?}", &e);
            match e {
                E::A => println!("{}", 1),
                E::B => println!("{}", 2),
            }
        }
        "#,
        "
        A
        B
        2
        ",
    );
}

// A single-variant enum normally stores no discriminant; `#[repr]` forces one back in.
#[test]
fn enum_repr_on_single_variant() {
    assert_output(
        r#"
        #[repr(u8)]
        #[derive(Debug)]
        enum E {
            V(u32),
        }

        fn main() {
            let e = E::V(9);
            println!("{:?}", &e);
            match e {
                E::V(v) => println!("{}", v),
            }
        }
        "#,
        "
        V(9)
        9
        ",
    );
}

#[test]
fn generic_enum() {
    assert_output(
        r#"
        #[derive(Debug)]
        enum E<T> {
            A(T),
            B,
        }

        fn f(e: E<u32>) {
            match e {
                E::A(v) => println!("{}", v),
                E::B => println!("{}", 0),
            }
        }
        fn main() {
            let a = E::A(7);
            println!("{:?}", a);
            f(E::A(1));
            f(E::B);
        }
        "#,
        "
        A(7)
        1
        0
        ",
    );
}

// Selecting `impl<T: Tr> Tr2 for E<T>` for a concrete `E<S>` has to infer `T` by walking
// the enum's generic arguments. The struct form of this is covered by
// `generics::generic_trait_impl_uses_impl_bound`; the enum arm has its own code path.
#[test]
fn generic_enum_trait_impl_uses_impl_bound() {
    assert_output(
        r#"
        trait Tr {
            fn f(self);
        }

        trait Tr2 {
            fn f2(self);
        }

        enum E<T> {
            A(T),
        }

        impl<T: Tr> Tr2 for E<T> {
            fn f2(self) {
                match self {
                    E::A(v) => v.f(),
                }
            }
        }

        struct S;
        impl Tr for S {
            fn f(self) {
                println!("{}", 1);
            }
        }

        fn main() {
            E::A(S).f2();
        }
        "#,
        "1",
    );
}

#[test]
fn tuple_variant_wrong_field_count() {
    assert_error!(
        r#"
        enum E {
            V(u32, u32),
        }
        fn main() {
            let e = E::V(1);
        }
        "#,
        rustc: "this enum variant takes 2 arguments but 1 argument was supplied",
        @"
    Error: invalid number of arguments: expected 2, provided 1
       ╭─[ main.rs:5:13 ]
       │
     5 │     let e = E::V(1);
       │             ───┬───
       │                ╰───── invalid number of arguments
    ───╯
    "
    );
}

#[test]
fn named_field_on_tuple_variant() {
    assert_error!(
        r#"
        enum E {
            V(u32),
        }

        fn main() {
            let e = E::V { x: 1 };
        }
        "#,
        rustc: "variant `E::V` has no field named `x`",
        @"
    Error: expected unnamed fields for enum variant `Type(E)::V`, provided `x`
       ╭─[ main.rs:6:20 ]
       │
     6 │     let e = E::V { x: 1 };
       │                    ┬
       │                    ╰── unexpected named field
    ───╯
    "
    );
}

#[test]
fn unit_variant_with_field() {
    assert_error!(
        r#"
        enum E {
            V,
        }

        fn main() {
            let e = E::V { x: 1 };
        }
        "#,
        rustc: "variant `E::V` has no field named `x`",
        @"
    Error: enum variant `Type(E)::V` has no field named `x`
       ╭─[ main.rs:6:20 ]
       │
     6 │     let e = E::V { x: 1 };
       │                    ┬
       │                    ╰── no such field
    ───╯
    "
    );
}

/// A discriminant is analysed as a const body rooted in the enum's scope, so a block in one
/// needs a scope of its own there.
#[test]
fn discriminant_containing_block() {
    assert_output(
        r#"
        enum E {
            A = { 7 },
            B = 9,
            C = { let base = 10; base + 2 },
        }

        fn main() {
            println!("{}", E::A as u32);
            println!("{}", E::B as u32);
            println!("{}", E::C as u32);
        }
        "#,
        "
        7
        9
        12
        ",
    );
}

// An enum is as wide as its largest variant, so a smaller one writes only part of it. The
// rest is never initialized -- a union is the only way to look at it, since the discriminant
// keeps a pattern from reaching bytes the live variant does not own.
//
// `#[repr(u64)]` so that the enum is exactly as wide as the `u128` the union reads it
// through: a narrowed tag would leave bytes that belong to no variant at all, which is a
// different thing from a variant's own padding.

#[test]
fn smaller_variant_leaves_its_padding_uninitialized() {
    assert_error!(
        r#"
        #[derive(Clone, Copy)]
        #[repr(u64)]
        enum E {
            Small,
            Big(u64),
        }

        union Raw {
            e: E,
            bits: u128,
        }

        fn main() {
            let r = Raw { e: E::Small };
            println!("{}", unsafe { r.bits } == 0);
        }
        "#,
        rustc: skip("undefined behavior"),
        @r#"
    Error: attempt to read uninitialized memory
        ╭─[ main.rs:15:20 ]
        │
     15 │     println!("{}", unsafe { r.bits } == 0);
        │                    ────────┬────────
        │                            ╰────────── uninitialized
    ────╯
    "#
    );
}

#[test]
fn largest_variant_initializes_the_whole_enum() {
    assert_output(
        r#"
        #[derive(Clone, Copy)]
        #[repr(u64)]
        enum E {
            Small,
            Big(u64),
        }

        union Raw {
            e: E,
            bits: u128,
        }

        fn main() {
            let r = Raw { e: E::Big(0) };
            println!("{}", unsafe { r.bits });
        }
        "#,
        "1",
    );
}
