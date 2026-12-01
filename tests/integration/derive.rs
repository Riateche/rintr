//! `#[derive(Debug)]`: the impl is written by the interpreter, in the shape `rustc` gives
//! it. The other derivable traits are not implemented and their `derive`s are ignored.

use crate::{assert_error, runner::assert_output};

#[test]
fn debug_for_structs() {
    assert_output(
        r#"
        #[derive(Debug)]
        struct Named {
            speed: u32,
            fast: bool,
        }
        #[derive(Debug)]
        struct Tuple(u32, char);
        #[derive(Debug)]
        struct Unit;
        #[derive(Debug)]
        struct EmptyNamed {}
        #[derive(Debug)]
        struct EmptyTuple();
        #[derive(Debug)]
        struct One {
            r#type: u8,
        }

        fn main() {
            println!(
                "{:?}",
                Named {
                    speed: 1,
                    fast: true
                }
            );
            println!("{:?}", Tuple(2, 'x'));
            println!("{:?}", Unit);
            println!("{:?}", EmptyNamed {});
            println!("{:?}", EmptyTuple());
            println!("{:?}", One { r#type: 3 });
        }
        "#,
        "
        Named { speed: 1, fast: true }
        Tuple(2, 'x')
        Unit
        EmptyNamed
        EmptyTuple
        One { type: 3 }
        ",
    );
}

#[test]
fn debug_for_enums() {
    assert_output(
        r#"
        #[derive(Debug)]
        enum Operator {
            Add,
            Sub(i32),
            Mul(i32, i32),
            Div { a: u64, b: bool },
        }

        fn main() {
            println!("{:?}", Operator::Add);
            println!("{:?}", Operator::Sub(1));
            println!("{:?}", Operator::Mul(1, -2));
            println!("{:?}", Operator::Div { a: 13, b: true });
            println!("{:?}", [Operator::Add, Operator::Sub(5)]);
        }
        "#,
        "
        Add
        Sub(1)
        Mul(1, -2)
        Div { a: 13, b: true }
        [Add, Sub(5)]
        ",
    );
}

/// Up to five fields are passed one by one; more than that are passed as a slice.
#[test]
fn debug_with_many_fields() {
    assert_output(
        r#"
        #[derive(Debug)]
        struct Five {
            a: u8,
            b: u8,
            c: u8,
            d: u8,
            e: u8,
        }
        #[derive(Debug)]
        struct Six {
            a: u8,
            b: u8,
            c: u8,
            d: u8,
            e: u8,
            f: u8,
        }
        #[derive(Debug)]
        struct SixTuple(u8, u8, u8, u8, u8, u8);
        #[derive(Debug)]
        enum E {
            Named {
                a: u8,
                b: u8,
                c: u8,
                d: u8,
                e: u8,
                f: u8,
            },
            Tuple(u8, u8, u8, u8, u8, u8),
        }

        fn main() {
            println!(
                "{:?}",
                Five {
                    a: 1,
                    b: 2,
                    c: 3,
                    d: 4,
                    e: 5
                }
            );
            println!(
                "{:?}",
                Six {
                    a: 1,
                    b: 2,
                    c: 3,
                    d: 4,
                    e: 5,
                    f: 6
                }
            );
            println!("{:?}", SixTuple(1, 2, 3, 4, 5, 6));
            println!(
                "{:?}",
                E::Named {
                    a: 1,
                    b: 2,
                    c: 3,
                    d: 4,
                    e: 5,
                    f: 6
                }
            );
            println!("{:?}", E::Tuple(1, 2, 3, 4, 5, 6));
        }
        "#,
        "
        Five { a: 1, b: 2, c: 3, d: 4, e: 5 }
        Six { a: 1, b: 2, c: 3, d: 4, e: 5, f: 6 }
        SixTuple(1, 2, 3, 4, 5, 6)
        Named { a: 1, b: 2, c: 3, d: 4, e: 5, f: 6 }
        Tuple(1, 2, 3, 4, 5, 6)
        ",
    );
}

#[test]
fn debug_of_nested_values() {
    assert_output(
        r#"
        #[derive(Debug)]
        struct Engine {
            horses: u32,
        }
        #[derive(Debug)]
        struct Car {
            engine: Engine,
            wheels: [u8; 2],
            owner: Option<Owner>,
        }
        #[derive(Debug)]
        enum Owner {
            Person(&'static str),
        }

        fn main() {
            let car = Car {
                engine: Engine { horses: 3 },
                wheels: [1, 2],
                owner: Some(Owner::Person("me")),
            };
            println!("{:?}", car);
            println!("{:?}", &car.engine);
            println!("{car:?} {}", 1);
        }
        "#,
        r#"
        Car { engine: Engine { horses: 3 }, wheels: [1, 2], owner: Some(Person("me")) }
        Engine { horses: 3 }
        Car { engine: Engine { horses: 3 }, wheels: [1, 2], owner: Some(Person("me")) } 1
        "#,
    );
}

/// Every type parameter is bound by `Debug`; a default of a parameter is not repeated in
/// the impl, and neither is one of a const parameter.
#[test]
fn debug_for_generic_types() {
    assert_output(
        r#"
        #[derive(Debug)]
        struct Wrapper<T>(T);
        #[derive(Debug)]
        struct Pair<'a, A, B = u32, const N: usize = 2> {
            first: &'a A,
            rest: [B; N],
        }
        #[derive(Debug)]
        enum Choice<T>
        where
            T: Copy,
        {
            Value(T),
            Nothing,
        }

        fn main() {
            println!("{:?}", Wrapper(1_u8));
            println!("{:?}", Wrapper(Wrapper(())));
            println!(
                "{:?}",
                Pair {
                    first: &true,
                    rest: [1_u32, 2]
                }
            );
            println!("{:?}", Choice::Value(1.5_f64));
            println!("{:?}", Choice::<u8>::Nothing);
        }
        "#,
        "
        Wrapper(1)
        Wrapper(Wrapper(()))
        Pair { first: true, rest: [1, 2] }
        Value(1.5)
        Nothing
        ",
    );
}

/// A field whose type is an associated type of a parameter needs a bound of its own:
/// `T: Debug` says nothing about `T::Output`.
#[test]
fn debug_with_associated_type_field() {
    assert_output(
        r#"
        trait Tr {
            type Output;
        }
        struct Marker;
        impl Tr for Marker {
            type Output = u32;
        }
        #[derive(Debug)]
        struct Marker2;
        impl Tr for Marker2 {
            type Output = (u8, u8);
        }
        #[derive(Debug)]
        struct Holder<T: Tr>(T::Output);
        #[derive(Debug)]
        struct Both<T: Tr> {
            marker: T,
            values: [T::Output; 1],
        }

        fn main() {
            let holder: Holder<Marker2> = Holder((1, 2));
            println!("{:?}", holder);
            println!(
                "{:?}",
                Both {
                    marker: Marker2,
                    values: [(3, 4)]
                }
            );
        }
        "#,
        "
        Holder((1, 2))
        Both { marker: Marker2, values: [(3, 4)] }
        ",
    );
}

/// The impl goes wherever the item is: in a module, or among the statements of a block.
#[test]
fn debug_for_items_in_modules_and_blocks() {
    assert_output(
        r#"
        mod outer {
            pub mod inner {
                #[derive(Debug)]
                pub struct Deep(pub u8);
            }
            #[derive(Debug)]
            pub enum Shallow {
                A,
            }
        }

        fn main() {
            #[derive(Debug)]
            struct Local {
                x: u8,
            }
            println!("{:?}", outer::inner::Deep(1));
            println!("{:?}", outer::Shallow::A);
            println!("{:?}", Local { x: 2 });
            let closure = || {
                #[derive(Debug)]
                enum InClosure {
                    B(bool),
                }
                println!("{:?}", InClosure::B(false));
            };
            closure();
        }
        "#,
        "
        Deep(1)
        A
        Local { x: 2 }
        B(false)
        ",
    );
}

/// `Debug` is found among the other traits of the attribute, by any path, and in any of
/// several attributes.
#[test]
fn debug_among_other_derives() {
    assert_output(
        r#"
        #[derive(Clone, core::fmt::Debug, Copy)]
        struct A(u8);
        #[rustfmt::skip]
        #[derive(Clone)]
        #[derive(Debug)]
        struct B(u8);

        fn main() {
            println!("{:?}", A(1));
            println!("{:?}", B(2));
        }
        "#,
        "
        A(1)
        B(2)
        ",
    );
}

#[test]
fn debug_needs_debug_fields() {
    assert_error!(
        r#"
        struct Opaque;
        #[derive(Debug)]
        struct Holder(Opaque);

        fn main() {
            println!("{:?}", Holder(Opaque));
        }
        "#,
        rustc: "`Opaque` doesn't implement `Debug`",
        @"
    Error: type mismatch: expected `&dyn core::fmt::Debug`, provided `&&crate::Opaque`
       ╭─[ main.rs:2:10 ]
       │
     2 │ #[derive(Debug)]
       │          ──┬──
       │            ╰──── type mismatch
       │
       │ Note 1: the trait bound `&crate::Opaque: core::fmt::Debug` is not satisfied
       │
       │ Note 2: trait `core::fmt::Debug` is not implemented for type `&crate::Opaque`
       │
       │ Note 3: the trait bound `crate::Opaque: core::fmt::Debug` is not satisfied
       │
       │ Note 4: trait `core::fmt::Debug` is not implemented for struct `crate::Opaque`
       │
       │ Note 5: the trait bound `crate::Opaque: core::marker::FnPtr` is not satisfied
       │
       │ Note 6: the trait bound `&crate::Opaque: core::marker::FnPtr` is not satisfied
    ───╯
    "
    );
}

#[test]
fn debug_cannot_be_derived_for_unions() {
    assert_error!(
        r#"
        #[derive(Debug)]
        union Bits {
            i: u32,
            f: f32,
        }

        fn main() {}
        "#,
        rustc: "this trait cannot be derived for unions",
        @"
    Error: `Debug` cannot be derived for unions
       ╭─[ main.rs:1:10 ]
       │
     1 │ #[derive(Debug)]
       │          ──┬──
       │            ╰──── cannot be derived for a union
    ───╯
    "
    );
}
