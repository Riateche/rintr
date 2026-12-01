//! Niche optimization: an enum hiding its tag in values a field can never hold.
//!
//! Every expected size and byte value here is what `rustc` 1.96 gives on a 64-bit target.

use crate::runner::assert_output;

/// A primitive's invalid values are enough to tell `None` apart, so `Option` adds nothing.
#[test]
fn option_of_primitive_sizes() {
    assert_output(
        r#"
        use core::mem::size_of;
        fn main() {
            println!("{}", size_of::<Option<&u8>>());
            println!("{}", size_of::<Option<&mut u8>>());
            println!("{}", size_of::<Option<&[u8]>>());
            println!("{}", size_of::<Option<&str>>());
            println!("{}", size_of::<Option<&dyn core::fmt::Debug>>());
            println!("{}", size_of::<Option<fn()>>());
            println!("{}", size_of::<Option<bool>>());
            println!("{}", size_of::<Option<Option<bool>>>());
            println!("{}", size_of::<Option<char>>());
        }
        "#,
        "
        8
        8
        16
        16
        16
        8
        1
        1
        4
        ",
    );
}

/// A type with no invalid values leaves `Option` a tag of its own to add.
#[test]
fn option_without_niche_sizes() {
    assert_output(
        r#"
        use core::mem::size_of;
        fn main() {
            println!("{}", size_of::<Option<u8>>());
            println!("{}", size_of::<Option<u32>>());
            println!("{}", size_of::<Option<*const u8>>());
            println!("{}", size_of::<Option<[&u8; 0]>>());
            println!("{}", size_of::<Option<()>>());
        }
        "#,
        "
        2
        8
        16
        8
        1
        ",
    );
}

/// The niches `core` declares: `NonNull` through `rustc_layout_scalar_valid_range_start`,
/// the `NonZero` family and `Duration`'s nanoseconds through pattern types, and
/// `Ordering` and `Layout`'s alignment through an enum's unused tag values.
#[test]
fn option_of_core_type_sizes() {
    assert_output(
        r#"
        extern crate alloc;

        use core::mem::size_of;
        use core::num::{NonZeroI64, NonZeroU8, NonZeroU32, NonZeroUsize};
        fn main() {
            println!("{}", size_of::<Option<core::ptr::NonNull<u8>>>());
            println!("{}", size_of::<Option<core::ptr::NonNull<[u8]>>>());
            println!("{}", size_of::<Option<NonZeroU8>>());
            println!("{}", size_of::<Option<NonZeroU32>>());
            println!("{}", size_of::<Option<NonZeroI64>>());
            println!("{}", size_of::<Option<NonZeroUsize>>());
            println!("{}", size_of::<Option<core::cmp::Ordering>>());
            println!("{}", size_of::<Option<Option<core::cmp::Ordering>>>());
            println!("{}", size_of::<Option<core::time::Duration>>());
            println!("{}", size_of::<Option<core::alloc::Layout>>());
        }
        "#,
        "
        8
        16
        1
        4
        8
        8
        1
        1
        16
        16
        ",
    );
}

/// `Box` reaches `NonNull` through `Unique`, and `Vec` and `String` also have the spare
/// high bit of their capacity, so even a nested `Option` fits.
#[test]
fn option_of_alloc_type_sizes() {
    assert_output(
        r#"
        extern crate alloc;

        use alloc::{boxed::Box, string::String, vec::Vec};
        use core::mem::size_of;
        fn main() {
            println!("{}", size_of::<Option<Box<u8>>>());
            println!("{}", size_of::<Option<Box<[u8]>>>());
            println!("{}", size_of::<Option<Vec<u8>>>());
            println!("{}", size_of::<Option<Option<Vec<u8>>>>());
            println!("{}", size_of::<Option<String>>());
        }
        "#,
        "
        8
        16
        24
        24
        24
        ",
    );
}

/// Composites take the niche of a field, and arrays that of their elements.
#[test]
fn niche_in_composite_sizes() {
    assert_output(
        r#"
        use core::mem::size_of;
        struct Wrapper<'a> {
            _len: usize,
            _data: &'a u8,
        }
        fn main() {
            println!("{}", size_of::<Option<(u8, bool)>>());
            println!("{}", size_of::<Option<[&u8; 2]>>());
            println!("{}", size_of::<Option<Wrapper<'static>>>());
            println!("{}", size_of::<Result<&u8, ()>>());
            println!("{}", size_of::<Result<(), &u8>>());
        }
        "#,
        "
        2
        16
        16
        8
        8
        ",
    );
}

/// A variant that can never be constructed and has nothing to store needs no tag value,
/// so a `Result` that can only be `Ok` is just its value.
#[test]
fn absent_variant_sizes() {
    assert_output(
        r#"
        use core::convert::Infallible;
        use core::mem::size_of;
        fn main() {
            println!("{}", size_of::<Result<u8, Infallible>>());
            println!("{}", size_of::<Result<u32, Infallible>>());
            println!("{}", size_of::<Option<Infallible>>());
        }
        "#,
        "
        1
        4
        0
        ",
    );
}

/// User enums get the same layout as `core`'s: one dataful variant whose niche has room
/// for every other variant, or a variant that fits wholly before or after that niche.
#[test]
fn user_enum_sizes() {
    assert_output(
        r#"
        use core::mem::size_of;
        enum OneNull {
            A(&'static u8),
            B,
        }
        enum TwoNull {
            A(&'static u8),
            B,
            C,
        }
        enum ManyBools {
            A(bool),
            B,
            C,
            D,
        }
        enum BeforeNiche {
            A(u32, bool),
            B(u16),
        }
        enum AfterNiche {
            A(bool, u32),
            B(u16),
        }
        fn main() {
            println!("{}", size_of::<OneNull>());
            println!("{}", size_of::<TwoNull>());
            println!("{}", size_of::<ManyBools>());
            println!("{}", size_of::<BeforeNiche>());
            println!("{}", size_of::<AfterNiche>());
        }
        "#,
        "
        8
        16
        1
        8
        8
        ",
    );
}

/// `repr(C)` and `repr(int)` fix the layout to a tag followed by the fields, but that tag
/// still has unused values for an enclosing enum to take.
#[test]
fn fixed_repr_sizes() {
    assert_output(
        r#"
        use core::mem::size_of;
        #[allow(dead_code)]
        #[repr(C)]
        enum C {
            A(&'static u8),
            B,
        }
        #[allow(dead_code)]
        #[repr(u8)]
        enum U8 {
            A(&'static u8),
            B,
        }
        #[allow(dead_code)]
        #[repr(u8)]
        enum Fieldless {
            A,
            B,
            C,
        }
        fn main() {
            println!("{}", size_of::<C>());
            println!("{}", size_of::<U8>());
            println!("{}", size_of::<Option<Fieldless>>());
        }
        "#,
        "
        16
        16
        1
        ",
    );
}

/// The values chosen for the other variants, which have to agree with `rustc`'s for code
/// that transmutes, such as `NonZero::new`. Each is the first invalid value past the valid
/// range, or before it when growing that way would cross zero.
#[test]
fn niche_values() {
    assert_output(
        r#"
        use core::cmp::Ordering;
        use core::mem::transmute;
        use core::num::NonZeroU8;
        enum ManyBools {
            A(bool),
            B,
            C,
        }
        fn main() {
            unsafe {
                println!("{}", transmute::<Option<&u8>, usize>(None));
                println!("{}", transmute::<Option<bool>, u8>(None));
                println!("{}", transmute::<Option<bool>, u8>(Some(true)));
                println!("{}", transmute::<Option<Option<bool>>, u8>(Some(None)));
                println!("{}", transmute::<Option<Option<bool>>, u8>(None));
                println!("{}", transmute::<Option<char>, u32>(None));
                println!("{}", transmute::<Option<Ordering>, u8>(None));
                println!("{}", transmute::<Option<Option<Ordering>>, u8>(None));
                println!("{}", transmute::<Option<NonZeroU8>, u8>(None));
                println!("{}", transmute::<ManyBools, u8>(ManyBools::B));
                println!("{}", transmute::<ManyBools, u8>(ManyBools::C));
                println!("{}", transmute::<ManyBools, u8>(ManyBools::A(false)));
            }
        }
        "#,
        "
        0
        2
        1
        2
        3
        1114112
        2
        3
        0
        2
        3
        0
        ",
    );
}

/// Matching reads the variant back out of the niche, at every level of nesting.
#[test]
fn match_on_niche() {
    assert_output(
        r#"
        fn describe(value: Option<Option<bool>>) -> &'static str {
            match value {
                None => "none",
                Some(None) => "some none",
                Some(Some(false)) => "false",
                Some(Some(true)) => "true",
            }
        }
        fn main() {
            println!("{}", describe(None));
            println!("{}", describe(Some(None)));
            println!("{}", describe(Some(Some(false))));
            println!("{}", describe(Some(Some(true))));
            let x = 5u8;
            let reference: Option<&u8> = Some(&x);
            if let Some(value) = reference {
                println!("{}", value);
            }
            let reference: Option<&u8> = None;
            println!("{}", reference.is_none());
            let character: Option<char> = Some('z');
            println!("{:?}", character);
            println!("{:?}", None::<char>);
        }
        "#,
        "
        none
        some none
        false
        true
        5
        true
        Some('z')
        None
        ",
    );
}

/// `NonZero::new` transmutes the integer straight into an `Option<NonZero<_>>`, so the
/// zero it is given has to read back as `None`.
#[test]
fn non_zero_new() {
    assert_output(
        r#"
        use core::num::{NonZeroI32, NonZeroU32};
        fn main() {
            println!("{}", NonZeroU32::new(0).is_none());
            println!("{}", NonZeroU32::new(5).unwrap().get());
            println!("{}", NonZeroI32::new(-1).unwrap().get());
            println!("{}", core::mem::size_of::<Option<NonZeroU32>>());
        }
        "#,
        "
        true
        5
        -1
        4
        ",
    );
}

/// A niche deep inside an allocating type: the variant survives being moved around and
/// matched on, and the value inside survives with it.
#[test]
fn option_of_alloc_type_values() {
    assert_output(
        r#"
        extern crate alloc;

        use alloc::{boxed::Box, string::String, vec::Vec};
        fn main() {
            let mut items = Vec::new();
            items.push(7u32);
            let vector: Option<Vec<u32>> = Some(items);
            println!("{}", vector.is_some());
            match vector {
                Some(items) => println!("{}", items[0]),
                None => println!("{}", "none"),
            }
            let vector: Option<Vec<u32>> = None;
            println!("{}", vector.is_none());
            let string: Option<String> = Some(String::new());
            println!("{}", string.unwrap().len());
            let boxed: Option<Box<u32>> = Some(Box::new(3));
            println!("{}", boxed.is_some());
            let empty: Option<Box<u32>> = None;
            println!("{}", empty.is_none());
        }
        "#,
        "
        true
        7
        true
        0
        true
        true
        ",
    );
}

/// The variants placed around a niche keep their own field values.
#[test]
fn variants_around_niche_round_trip() {
    assert_output(
        r#"
        enum BeforeNiche {
            A(u32, bool),
            B(u16),
        }
        enum AfterNiche {
            A(bool, u32),
            B(u16),
        }
        fn before(value: BeforeNiche) {
            match value {
                BeforeNiche::A(number, flag) => {
                    println!("{}", number);
                    println!("{}", flag);
                }
                BeforeNiche::B(number) => println!("{}", number),
            }
        }
        fn after(value: AfterNiche) {
            match value {
                AfterNiche::A(flag, number) => {
                    println!("{}", flag);
                    println!("{}", number);
                }
                AfterNiche::B(number) => println!("{}", number),
            }
        }
        fn main() {
            before(BeforeNiche::A(1, true));
            before(BeforeNiche::B(65535));
            after(AfterNiche::A(false, 2));
            after(AfterNiche::B(65534));
        }
        "#,
        "
        1
        true
        65535
        false
        2
        65534
        ",
    );
}

/// Drop glue finds the variant through the niche too: `Some` drops its value once and
/// `None` drops nothing, whether it goes out of scope, is moved out or is overwritten.
#[test]
fn drop_through_niche() {
    assert_output(
        r#"
        struct Noisy(u8, bool);
        impl Drop for Noisy {
            fn drop(&mut self) {
                println!("{}", self.0);
            }
        }
        fn main() {
            {
                let _some: Option<Noisy> = Some(Noisy(1, true));
                let _none: Option<Noisy> = None;
                println!("{}", core::mem::size_of::<Option<Noisy>>());
            }
            let moved: Option<Noisy> = Some(Noisy(2, false));
            drop(moved);
            let mut replaced: Option<Noisy> = Some(Noisy(3, true));
            replaced = None;
            println!("{}", replaced.is_none());
        }
        "#,
        "
        2
        1
        2
        3
        true
        ",
    );
}

/// A reference to a zero-sized value still has a non-null address, or it would read back
/// as `None`.
#[test]
fn reference_to_zero_sized_value() {
    assert_output(
        r#"
        struct Empty;
        fn main() {
            let unit = ();
            let reference: Option<&()> = Some(&unit);
            println!("{}", reference.is_some());
            let empty = Empty;
            let reference: Option<&Empty> = Some(&empty);
            println!("{}", reference.is_some());
            println!("{}", core::mem::size_of::<Option<&()>>());
        }
        "#,
        "
        true
        true
        8
        ",
    );
}

/// Uninhabitedness is structural: a struct holding a `!` has no values either.
#[test]
fn uninhabited_struct_makes_variant_absent() {
    assert_output(
        r#"
        use core::convert::Infallible;
        use core::mem::size_of;
        #[allow(dead_code)]
        struct Never(Infallible);
        fn main() {
            println!("{}", size_of::<Result<u16, Never>>());
            println!("{}", size_of::<Result<u16, (Infallible, ())>>());
        }
        "#,
        "
        2
        2
        ",
    );
}

/// Moving the payload out takes the niche with it, since the tag lives in the payload's
/// bytes. Dropping what is left still has to know the variant, and finds nothing to drop.
#[test]
fn move_out_of_niche_variant() {
    assert_output(
        r#"
        extern crate alloc;

        use alloc::{string::String, vec::Vec};
        fn main() {
            let vector: Option<Vec<u8>> = Some(Vec::new());
            match vector {
                Some(items) => println!("{}", items.len()),
                None => {}
            }
            let string: Option<String> = Some(String::new());
            println!("{}", string.unwrap().len());
        }
        "#,
        "
        0
        0
        ",
    );
}
