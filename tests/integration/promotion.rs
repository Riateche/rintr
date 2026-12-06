//! Values that are kept for the rest of the program: a constant that is borrowed, which
//! `rustc` promotes to a static, and a temporary that the initializer of a const or a static
//! extends.

use crate::{assert_body, assert_error, runner::assert_output};

#[test]
fn reference_to_a_constant_is_static() {
    assert_output(
        r#"
        const PAIR: (u32, u32) = (3, 4);

        fn five() -> &'static u32 {
            &5
        }

        fn main() {
            let sum: &'static i32 = &(1 + 2);
            let negative: &'static i32 = &-1;
            let field: &'static u32 = &PAIR.0;
            let nested: &'static &'static u32 = &&9;
            let tuple: &'static (u8, bool) = &(1, true);
            let array: &'static [u32; 2] = &[7, 8];
            let slice: &'static [u32] = &[1, 2, 3];
            let empty: &'static mut [u32] = &mut [];
            println!("{} {} {} {} {}", five(), sum, negative, field, nested);
            println!("{:?} {:?} {:?} {}", tuple, array, slice, empty.len());
        }
        "#,
        "
        5 3 -1 3 9
        (1, true) [7, 8] [1, 2, 3] 0
        ",
    );
}

/// What is written is what counts, not what the type could hold: there is no `String` to
/// drop in a `None`, and no `Cell` to write to.
#[test]
fn constant_of_a_type_that_could_need_drop_is_promoted() {
    assert_output(
        r#"
        extern crate alloc;

        use alloc::string::String;
        use core::cell::Cell;

        #[derive(Debug)]
        struct Named {
            name: Option<String>,
            id: u32,
        }

        fn main() {
            let none: &'static Option<String> = &None;
            let named: &'static Named = &Named { name: None, id: 3 };
            let cell: &'static Option<Cell<u8>> = &None;
            let empty: &'static [String; 0] = &[];
            println!("{:?} {:?} {} {}", none, named, cell.is_none(), empty.len());
        }
        "#,
        "None Named { name: None, id: 3 } true 0",
    );
}

/// The constant is the same memory every time the borrow is evaluated.
#[test]
fn promoted_constant_is_evaluated_once() {
    assert_output(
        r#"
        extern crate alloc;

        use alloc::vec::Vec;

        fn five() -> &'static u32 {
            &5
        }

        fn main() {
            let mut kept: Vec<&'static u32> = Vec::new();
            for _ in 0..3 {
                kept.push(&7);
            }
            println!("{:?}", kept);
            println!("{}", core::ptr::eq(kept[0], kept[2]));
            println!("{}", core::ptr::eq(five(), five()));
        }
        "#,
        "
        [7, 7, 7]
        true
        true
        ",
    );
}

/// A promoted constant can name the generic parameters of the function and of the `impl`
/// it is written in, and is a constant of its own for each set of them.
#[test]
fn promoted_constant_in_generic_code() {
    assert_output(
        r#"
        extern crate alloc;

        use alloc::string::String;

        struct Holder<T>(T);

        impl<T> Holder<T> {
            fn nothing() -> &'static Option<T> {
                &None
            }

            fn pair<U>() -> &'static (Option<T>, Option<U>) {
                &(None, None)
            }
        }

        fn empty<T>() -> &'static [T] {
            &[]
        }

        fn repeated<const N: usize>() -> &'static [u8; N] {
            &[1; N]
        }

        fn main() {
            let (text, byte) = (Holder::<String>::nothing(), Holder::<u8>::nothing());
            println!("{:?} {:?}", text, byte);
            println!("{:?}", Holder::<u8>::pair::<String>());
            println!("{} {}", empty::<String>().len(), empty::<u64>().len());
            println!("{:?} {:?}", repeated::<2>(), repeated::<3>());
        }
        "#,
        "
        None None
        (None, None)
        0 0
        [1, 1] [1, 1, 1]
        ",
    );
}

#[test]
fn promoted_constant_in_a_closure() {
    assert_output(
        r#"
        fn nothing<T>() -> &'static Option<T> {
            let make = || -> &'static Option<T> { &None };
            make()
        }

        fn main() {
            let seven = || -> &'static u32 { &7 };
            println!("{} {:?}", seven(), nothing::<u8>());
        }
        "#,
        "7 None",
    );
}

#[test]
fn promoted_constant_is_shown_after_the_body() {
    assert_body!(
        r#"
        fn pick(c: bool) -> &'static (u32, u32) {
            let mut r = &(1, 2);
            if c {
                r = &(3, 4);
            }
            r
        }

        fn main() {}
        "#,
        "pick",
        @"
    fn pick(c: bool) -> &(u32, u32) {
        let r: &(u32, u32);
        let _return: &(u32, u32);
        let _low1: *const (u32, u32);
        let _low2: &(u32, u32);
        let _low3: *const (u32, u32);

        {
            _low1 = &raw promoted0;
            r = &(*_low1);
            drop _low1;
        }
        if c {
            {
                _low3 = &raw promoted1;
                _low2 = &(*_low3);
                r = _low2;
                drop _low3, _low2;
            }
        }
        _return = r;
        drop r, c;
    }

    promoted0:
    fn _() -> (u32, u32) {
        let _return: (u32, u32);
        let _low1: u32;
        let _low2: u32;

        _low1 = 1;
        _low2 = 2;
        _return = (_low1, _low2);
        drop _low2, _low1;
    }

    promoted1:
    fn _() -> (u32, u32) {
        let _return: (u32, u32);
        let _low1: u32;
        let _low2: u32;

        _low1 = 3;
        _low2 = 4;
        _return = (_low1, _low2);
        drop _low2, _low1;
    }
    "
    );
}

/// A value that needs drop is not a constant `rustc` promotes, however constant it looks.
#[test]
fn value_that_needs_drop_is_not_promoted() {
    assert_error!(
        r#"
        struct D(u32);

        impl Drop for D {
            fn drop(&mut self) {}
        }

        fn main() {
            let r;
            r = &D(1);
            println!("{}", r.0);
        }
        "#,
        @r#"
    Error: temporary value dropped while borrowed
        ╭─[ main.rs:9:9 ]
        │
      9 │     r = &D(1);
        │         ──┬──┬
        │           ╰───── creates a temporary value which is freed while still in use
        │              │
        │              ╰── temporary value is freed at the end of this statement
     10 │     println!("{}", r.0);
        │     ───┬───
        │        ╰───── borrow later used here
    ────╯
    "#
    );
}

/// Nor is the result of a call, whatever it returns.
/// The field is a constant, but it is a part of a value that has to be dropped, which a
/// promoted value never is.
#[test]
fn field_of_a_value_that_needs_drop_is_not_promoted() {
    assert_output(
        r#"
        struct D(u32);

        impl Drop for D {
            fn drop(&mut self) {
                println!("drop {}", self.0);
            }
        }

        fn main() {
            let field = &D(1).0;
            println!("{}", D(2).0);
            println!("{}", field);
        }
        "#,
        "
        2
        drop 2
        1
        drop 1
        ",
    );
}

#[test]
fn result_of_a_call_is_not_promoted() {
    assert_error!(
        r#"
        const fn one() -> u32 {
            1
        }

        fn main() {
            let r: &'static u32 = &one();
            println!("{}", r);
        }
        "#,
        @"
    Error: temporary value dropped while borrowed
       ╭─[ main.rs:6:27 ]
       │
     6 │     let r: &'static u32 = &one();
       │                           ───┬──
       │                              ╰──── creates a temporary value which is freed while still in use
       │
     8 │ }
       │ ┬
       │ ╰── temporary value is freed at the end of this statement
    ───╯
    "
    );
}

/// A division is only a constant if it cannot fail.
#[test]
fn division_by_a_constant_that_may_be_zero_is_not_promoted() {
    assert_error!(
        r#"
        const ZERO: u32 = 0;

        fn main() {
            let fine: &'static u32 = &(6 / 2);
            let r: &'static u32 = &(6 / ZERO);
            println!("{} {}", fine, r);
        }
        "#,
        @"
    Error: temporary value dropped while borrowed
       ╭─[ main.rs:5:27 ]
       │
     5 │     let r: &'static u32 = &(6 / ZERO);
       │                           ─────┬─────
       │                                ╰─────── creates a temporary value which is freed while still in use
       │
     7 │ }
       │ ┬
       │ ╰── temporary value is freed at the end of this statement
    ───╯
    "
    );
}

#[test]
fn const_refers_to_a_temporary() {
    assert_output(
        r#"
        extern crate alloc;

        use alloc::vec::Vec;

        struct Config {
            name: &'static str,
            sizes: &'static [u32],
            extra: &'static Vec<u8>,
        }

        const FIVE: &u32 = &5;
        const EMPTY: &Vec<i32> = &Vec::new();
        const CONFIG: Config = Config {
            name: "config",
            sizes: &[1, 2, 3],
            extra: &Vec::new(),
        };
        const TUPLE: (&Vec<u8>, u32) = (&Vec::new(), 1);
        const NESTED: &[&[u32]] = &[&[1], &[2, 3]];

        fn main() {
            println!("{} {}", FIVE, EMPTY.len());
            println!("{} {:?} {}", CONFIG.name, CONFIG.sizes, CONFIG.extra.len());
            println!("{} {} {:?}", TUPLE.0.len(), TUPLE.1, NESTED);
        }
        "#,
        "
        5 0
        config [1, 2, 3] 0
        0 1 [[1], [2, 3]]
        ",
    );
}

/// The temporaries of the initializer of a static are never dropped.
#[test]
fn static_refers_to_a_temporary() {
    assert_output(
        r#"
        struct D(u32);

        impl Drop for D {
            fn drop(&mut self) {
                println!("drop {}", self.0);
            }
        }

        const fn make(n: u32) -> D {
            D(n)
        }

        struct Wrapper(&'static D);

        static ONE: &D = &make(1);
        static SLICE: &[D] = &[make(2), make(3)];
        static FIELD: &u32 = &make(4).0;
        static SOME: Option<&D> = Some(&make(5));
        static WRAPPED: Wrapper = Wrapper(&make(6));
        static BLOCK: &D = { &make(7) };
        static BRANCH: &D = if true { &make(8) } else { &make(9) };

        fn main() {
            println!("{} {} {}", ONE.0, SLICE[0].0 + SLICE[1].0, FIELD);
            println!("{} {}", SOME.unwrap().0, WRAPPED.0.0);
            println!("{} {}", BLOCK.0, BRANCH.0);
            println!("{}", core::ptr::eq(ONE, ONE));
        }
        "#,
        "
        1 5 4
        5 6
        7 8
        true
        ",
    );
}

/// The temporary is the one place every use of the static leads to.
#[test]
fn temporary_of_a_static_is_written_through() {
    assert_output(
        r#"
        static mut BYTES: &mut [u8] = &mut [1, 2, 3];

        fn bump() -> u8 {
            unsafe {
                let bytes = &mut *(&raw mut BYTES);
                bytes[0] += 1;
                bytes[0]
            }
        }

        fn main() {
            bump();
            println!("{}", bump());
        }
        "#,
        "3",
    );
}

#[test]
fn associated_const_refers_to_a_temporary() {
    assert_output(
        r#"
        extern crate alloc;

        use alloc::vec::Vec;

        struct Holder<T>(T);

        impl<T: 'static> Holder<T> {
            const EMPTY: &'static Vec<T> = &Vec::new();
            const NONE: &'static Option<T> = &None;
        }

        trait Named {
            const NAMES: &'static [&'static str];
        }

        impl Named for u8 {
            const NAMES: &'static [&'static str] = &["u8", "byte"];
        }

        fn names<T: Named>() -> &'static [&'static str] {
            T::NAMES
        }

        fn main() {
            let (bytes, numbers) = (Holder::<u8>::EMPTY, Holder::<i64>::EMPTY);
            println!("{} {}", bytes.len(), numbers.len());
            println!("{:?} {:?}", Holder::<u8>::NONE, names::<u8>());
        }
        "#,
        "
        0 0
        None [\"u8\", \"byte\"]
        ",
    );
}

/// Only what the form of the initializer extends is kept: the argument of a call is a
/// temporary like any other. `rustc` gets no further than the drop of it, which it cannot
/// run where a const is evaluated.
#[test]
fn argument_of_a_call_in_a_const_is_not_extended() {
    assert_error!(
        r#"
        struct D(u32);

        impl Drop for D {
            fn drop(&mut self) {}
        }

        const fn make(n: u32) -> D {
            D(n)
        }

        const fn same(d: &D) -> &D {
            d
        }

        const KEPT: &D = same(&make(1));

        fn main() {
            println!("{}", KEPT.0);
        }
        "#,
        rustc: "destructor of `D` cannot be evaluated at compile-time",
        @"
    Error: cannot return value referencing temporary value
        ╭─[ main.rs:15:18 ]
        │
     15 │ const KEPT: &D = same(&make(1));
        │                  ───────┬─┬────
        │                         ╰──────── returns a value referencing data owned by the current function
        │                           │
        │                           ╰────── value is borrowed here
    ────╯
    "
    );
}
