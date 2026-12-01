use crate::{assert_error, runner::assert_output};

#[test]
fn struct_initializer() {
    assert_output(
        r#"
        #[derive(Debug)]
        struct Car {
            speed: u32,
            price: u64,
        }
        fn main() {
            let car = Car {
                speed: 1,
                price: 2_u64,
            };
            println!("{:?}", car);
        }
        "#,
        "Car { speed: 1, price: 2 }",
    );
}

#[test]
fn struct_initializer_tuple() {
    assert_output(
        r#"
        #[derive(Debug)]
        struct Car(u32, u64);
        fn main() {
            let car = Car(1, 2_u64);
            println!("{:?}", car);
        }
        "#,
        "Car(1, 2)",
    );
}

#[test]
fn struct_initializer_unit() {
    assert_output(
        r#"
        #[derive(Debug)]
        struct Car;
        fn main() {
            let car = Car;
            println!("{:?}", car);
        }
        "#,
        "Car",
    );
}

#[test]
fn struct_initializer_unknown_field() {
    assert_error!(
        r#"
        struct Car {
            speed: u32,
            price: u64,
        }
        fn main() {
            let car = Car {
                speed: 1,
                price: 2_u64,
                wheels: 5,
            };
        }
        "#,
        rustc: fail,
        @"
    Error: struct `Car` has no field named `wheels`
       ╭─[ main.rs:9:9 ]
       │
     9 │         wheels: 5,
       │         ───┬──
       │            ╰──── no such field
    ───╯
    "
    );
}

#[test]
fn struct_initializer_missing_field() {
    assert_error!(
        r#"
        struct Car {
            speed: u32,
            price: u64,
        }
        fn main() {
            let car = Car { speed: 1 };
        }
        "#,
        rustc: "missing field `price` in initializer of `Car`",
        @"
    Error: missing field `price` in initializer of struct `Car`
       ╭─[ main.rs:6:15 ]
       │
     6 │     let car = Car { speed: 1 };
       │               ─┬─
       │                ╰─── missing fields
    ───╯
    "
    );
}

#[test]
fn struct_initializer_unexpected_number_field() {
    assert_error!(
        r#"
        struct Car {
            speed: u32,
            price: u64,
        }
        fn main() {
            let car = Car { speed: 1, 1: 2_u64 };
        }
        "#,
        rustc: "struct `Car` has no field named `1`",
        @"
    Error: expected named fields for struct `Car`, provided number `1`
       ╭─[ main.rs:6:31 ]
       │
     6 │     let car = Car { speed: 1, 1: 2_u64 };
       │                               ┬
       │                               ╰── unexpected number field
    ───╯
    "
    );
}

#[test]
fn struct_initializer_type_mismatch() {
    assert_error!(
        r#"
        struct Car {
            speed: u32,
            price: u64,
        }
        fn main() {
            let car = Car {
                speed: 1,
                price: true,
            };
        }
        "#,
        rustc: [
            "mismatched types",
            "expected `u64`, found `bool`",
        ],
        @"
    Error: type mismatch: expected `u64`, provided `bool`
       ╭─[ main.rs:8:16 ]
       │
     8 │         price: true,
       │                ──┬─
       │                  ╰─── type mismatch
    ───╯
    "
    );
}

#[test]
fn struct_in_struct() {
    assert_output(
        r#"
        #[derive(Debug)]
        struct Engine {
            horses: usize,
        }
        #[derive(Debug)]
        struct Car {
            speed: u32,
            price: u64,
            engine: Engine,
        }

        fn main() {
            let car = Car {
                speed: 1,
                price: 2,
                engine: Engine { horses: 3 },
            };
            println!("{:?}", car);
        }
        "#,
        "Car { speed: 1, price: 2, engine: Engine { horses: 3 } }",
    );
}

#[test]
fn struct_in_struct_reversed() {
    assert_output(
        r#"
        #[derive(Debug)]
        struct Car {
            speed: u32,
            price: u64,
            engine: Engine,
        }
        #[derive(Debug)]
        struct Engine {
            horses: usize,
        }

        fn main() {
            let car = Car {
                speed: 1,
                price: 2,
                engine: Engine { horses: 3 },
            };
            println!("{:?}", car);
        }
        "#,
        "Car { speed: 1, price: 2, engine: Engine { horses: 3 } }",
    );
}

#[test]
fn struct_in_struct_module() {
    assert_output(
        r#"
        use mod1::Engine;

        #[derive(Debug)]
        struct Car {
            speed: u32,
            price: u64,
            engine: Engine,
        }

        mod mod1 {
            #[derive(Debug)]
            pub struct Engine {
                pub horses: usize,
            }
        }

        fn main() {
            let car = Car {
                speed: 1,
                price: 2,
                engine: Engine { horses: 3 },
            };
            println!("{:?}", car);
        }
        "#,
        "Car { speed: 1, price: 2, engine: Engine { horses: 3 } }",
    );
}

#[test]
fn struct_field_access() {
    assert_output(
        r#"
        struct Car {
            speed: u32,
            price: u64,
        }
        fn main() {
            let car = Car {
                speed: 1,
                price: 2_u64,
            };
            println!("{}", car.speed);
            println!("{}", car.price);
        }
        "#,
        "
        1
        2
        ",
    );
}

#[test]
fn struct_field_access_by_ref() {
    assert_output(
        r#"
        struct Car {
            speed: u32,
            price: u64,
        }
        impl Car {
            fn f(&self) {
                println!("{}", self.speed);
                println!("{}", self.price);
            }
        }
        fn main() {
            let car = Car {
                speed: 1,
                price: 2_u64,
            };
            car.f();
        }
        "#,
        "
        1
        2
        ",
    );
}

// The missing-fields wording has four branches, chosen by how many fields are missing.
#[test]
fn struct_initializer_missing_two_fields() {
    assert_error!(
        r#"
        struct S {
            a: u32,
            b: u32,
            c: u32,
        }

        fn main() {
            let s = S { a: 1 };
        }
        "#,
        rustc: "missing fields `b` and `c` in initializer of `S`",
        @"
    Error: missing fields `b` and `c` in initializer of struct `S`
       ╭─[ main.rs:8:13 ]
       │
     8 │     let s = S { a: 1 };
       │             ┬
       │             ╰── missing fields
    ───╯
    "
    );
}

#[test]
fn struct_initializer_missing_three_fields() {
    assert_error!(
        r#"
        struct S {
            a: u32,
            b: u32,
            c: u32,
            d: u32,
        }

        fn main() {
            let s = S { a: 1 };
        }
        "#,
        rustc: "missing fields `b`, `c` and `d` in initializer of `S`",
        @"
    Error: missing fields `b`, `c` and `d` in initializer of struct `S`
       ╭─[ main.rs:9:13 ]
       │
     9 │     let s = S { a: 1 };
       │             ┬
       │             ╰── missing fields
    ───╯
    "
    );
}

#[test]
fn struct_initializer_missing_four_fields() {
    assert_error!(
        r#"
        struct S {
            a: u32,
            b: u32,
            c: u32,
            d: u32,
            e: u32,
        }

        fn main() {
            let s = S { a: 1 };
        }
        "#,
        rustc: "missing fields `b`, `c`, `d` and 1 other field in initializer of `S`",
        @"
    Error: missing fields `b`, `c`, `d` and 1 other field in initializer of struct `S`
        ╭─[ main.rs:10:13 ]
        │
     10 │     let s = S { a: 1 };
        │             ┬
        │             ╰── missing fields
    ────╯
    "
    );
}

#[test]
fn struct_initializer_missing_five_fields() {
    assert_error!(
        r#"
        struct S {
            a: u32,
            b: u32,
            c: u32,
            d: u32,
            e: u32,
            f: u32,
        }

        fn main() {
            let s = S { a: 1 };
        }
        "#,
        rustc: "missing fields `b`, `c`, `d` and 2 other fields in initializer of `S`",
        @"
    Error: missing fields `b`, `c`, `d` and 2 other fields in initializer of struct `S`
        ╭─[ main.rs:11:13 ]
        │
     11 │     let s = S { a: 1 };
        │             ┬
        │             ╰── missing fields
    ────╯
    "
    );
}

#[test]
fn struct_initializer_duplicate_field() {
    assert_error!(
        r#"
        struct S {
            a: u32,
            b: u32,
        }

        fn main() {
            let s = S { a: 1, a: 2, b: 3 };
        }
        "#,
        rustc: fail,
        @"
    Error: field `a` specified more than once
       ╭─[ main.rs:7:23 ]
       │
     7 │     let s = S { a: 1, a: 2, b: 3 };
       │                       ┬
       │                       ╰── used more than once
    ───╯
    "
    );
}

#[test]
fn struct_initializer_duplicate_field_by_index() {
    assert_error!(
        r#"
        struct S(u32, u32);
        fn main() {
            let s = S { 0: 1, 0: 2, 1: 3 };
        }
        "#,
        rustc: fail,
        @"
    Error: field `0` specified more than once
       ╭─[ main.rs:3:23 ]
       │
     3 │     let s = S { 0: 1, 0: 2, 1: 3 };
       │                       ┬
       │                       ╰── used more than once
    ───╯
    "
    );
}

#[test]
fn tuple_struct_initialized_by_index() {
    assert_output(
        r#"
        struct S(u32, u64);
        fn main() {
            let s = S { 0: 1, 1: 2 };
            println!("{}", s.0);
            println!("{}", s.1);
        }
        "#,
        "
        1
        2
        ",
    );
}

#[test]
fn struct_initializer_named_field_on_tuple_struct() {
    assert_error!(
        r#"
        struct S(u32);
        fn main() {
            let s = S { x: 1 };
        }
        "#,
        rustc: "struct `S` has no field named `x`",
        @"
    Error: expected unnamed fields for struct `S`, provided `x`
       ╭─[ main.rs:3:17 ]
       │
     3 │     let s = S { x: 1 };
       │                 ┬
       │                 ╰── unexpected named field
    ───╯
    "
    );
}

#[test]
fn self_value_requires_unit_or_tuple_struct() {
    assert_error!(
        r#"
        struct S {
            a: u32,
        }
        impl S {
            fn f() -> S {
                Self
            }
        }
        fn main() {
            let s = S::f();
            println!("{}", s.a);
        }
        "#,
        rustc: "the `Self` constructor can only be used with tuple or unit structs",
        @"
    Error: expected value, provided struct `crate::S`
       ╭─[ main.rs:6:9 ]
       │
     6 │         Self
       │         ──┬─
       │           ╰─── not a value
    ───╯
    "
    );
}

// A `u128` field is 16-aligned, so it pushes itself to offset 16 and takes the whole struct's
// alignment with it. `layout.rs` covers the arithmetic; this is about reading the fields back
// out across the padding.
#[test]
fn struct_with_overaligned_field() {
    assert_output(
        r#"
        #![feature(core_intrinsics)]
        #[repr(C)]
        struct S {
            a: u8,
            b: u128,
            c: u64,
        }
        fn main() {
            let s = S { a: 1, b: 2, c: 3 };
            println!("{}", s.a);
            println!("{}", s.b);
            println!("{}", s.c);
            println!("{}", core::mem::size_of::<S>());
            println!("{}", core::mem::align_of::<S>());
            println!("{}", const { core::intrinsics::offset_of::<S>(0, 1) });
            println!("{}", const { core::intrinsics::offset_of::<S>(0, 2) });
        }
        "#,
        "
        1
        2
        3
        48
        16
        16
        32
        ",
    );
}

/// This struct happens to need no padding, so its literal initializes every byte -- unlike a
/// padded one, or an enum whose smaller variants leave the rest untouched. See
/// `struct_padding_is_uninitialized` in `layout.rs`.
#[test]
fn struct_literal_initializes_every_byte() {
    assert_output(
        r#"
        #[derive(Clone, Copy)]
        struct S {
            a: u8,
            b: u8,
        }

        union Raw {
            s: S,
            bits: u16,
        }

        fn main() {
            println!("{}", core::mem::size_of::<S>());
            let r = Raw {
                s: S { a: 1, b: 2 },
            };
            println!("{}", unsafe { r.bits });
        }
        "#,
        "
        2
        513
        ",
    );
}
