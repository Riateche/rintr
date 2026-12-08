//! The lifetimes of a signature, which the body has to keep to: the ones it declares, the
//! ones it leaves out, and how they are declared to outlive each other.

use crate::{assert_error, runner::assert_output};

#[test]
fn reference_returned_for_another_lifetime() {
    assert_error!(
        r#"
        fn pick<'a, 'b>(x: &'a u32, _y: &'b u32) -> &'b u32 {
            x
        }

        fn main() {
            println!("{}", pick(&1, &2));
        }
        "#,
        @"
    Error: lifetime may not live long enough
       ╭─[ main.rs:2:5 ]
       │
     2 │     x
       │     ┬
       │     ╰── this requires that `'a` must outlive `'b`
    ───╯
    "
    );
}

#[test]
fn field_returned_for_another_lifetime() {
    assert_error!(
        r#"
        struct Holder<'a> {
            value: &'a u32,
        }

        fn pick<'a, 'b>(holder: Holder<'a>, _y: &'b u32) -> &'b u32 {
            holder.value
        }

        fn main() {
            println!("{}", pick(Holder { value: &1 }, &2));
        }
        "#,
        @"
    Error: lifetime may not live long enough
       ╭─[ main.rs:6:5 ]
       │
     6 │     holder.value
       │     ──────┬─────
       │           ╰─────── this requires that `'a` must outlive `'b`
    ───╯
    "
    );
}

#[test]
fn reference_returned_as_static() {
    assert_error!(
        r#"
        fn forever<'a>(x: &'a u32) -> &'static u32 {
            x
        }

        fn main() {
            println!("{}", forever(&1));
        }
        "#,
        @"
    Error: lifetime may not live long enough
       ╭─[ main.rs:2:5 ]
       │
     2 │     x
       │     ┬
       │     ╰── this requires that `'a` must outlive `'static`
    ───╯
    "
    );
}

#[test]
fn method_returns_an_argument_for_the_lifetime_of_the_receiver() {
    assert_error!(
        r#"
        struct Counter(u32);

        impl Counter {
            fn pick(&self, other: &u32) -> &u32 {
                other
            }
        }

        fn main() {
            println!("{}", Counter(1).pick(&2));
        }
        "#,
        @"
    Error: lifetime may not live long enough
       ╭─[ main.rs:5:9 ]
       │
     5 │         other
       │         ──┬──
       │           ╰──── this requires that `'2` must outlive `'1`
    ───╯
    "
    );
}

#[test]
fn method_returns_an_argument_for_a_lifetime_of_the_impl() {
    assert_error!(
        r#"
        struct Holder<'a> {
            value: &'a u32,
        }

        impl<'a> Holder<'a> {
            fn replace<'b>(&mut self, other: &'b u32) -> &'a u32 {
                other
            }
        }

        fn main() {
            let mut holder = Holder { value: &1 };
            println!("{}", holder.replace(&2));
        }
        "#,
        @"
    Error: lifetime may not live long enough
       ╭─[ main.rs:7:9 ]
       │
     7 │         other
       │         ──┬──
       │           ╰──── this requires that `'b` must outlive `'a`
    ───╯
    "
    );
}

#[test]
fn argument_stored_behind_a_mutable_reference_for_another_lifetime() {
    assert_error!(
        r#"
        fn store<'a, 'b>(slot: &mut &'a u32, value: &'b u32) {
            *slot = value;
        }

        fn main() {
            let mut slot = &1;
            store(&mut slot, &2);
            println!("{}", slot);
        }
        "#,
        @"
    Error: lifetime may not live long enough
       ╭─[ main.rs:2:5 ]
       │
     2 │     *slot = value;
       │     ──────┬──────
       │           ╰──────── this requires that `'b` must outlive `'a`
    ───╯
    "
    );
}

#[test]
fn argument_passed_on_as_static() {
    assert_error!(
        r#"
        fn keep(_value: &'static u32) {}

        fn pass<'a>(value: &'a u32) {
            keep(value);
        }

        fn main() {
            pass(&1);
        }
        "#,
        @"
    Error: borrowed data escapes outside of function
       ╭─[ main.rs:4:5 ]
       │
     4 │     keep(value);
       │     ─────┬─────
       │          ╰─────── argument requires that `'a` must outlive `'static`
    ───╯
    "
    );
}

#[test]
fn argument_bound_to_a_variable_declared_static() {
    assert_error!(
        r#"
        fn bind<'a>(value: &'a u32) {
            let kept: &'static u32 = value;
            println!("{}", kept);
        }

        fn main() {
            bind(&1);
        }
        "#,
        @"
    Error: lifetime may not live long enough
       ╭─[ main.rs:2:30 ]
       │
     2 │     let kept: &'static u32 = value;
       │                              ──┬──
       │                                ╰──── this requires that `'a` must outlive `'static`
    ───╯
    "
    );
}

#[test]
fn local_borrowed_for_a_variable_declared_static() {
    assert_error!(
        r#"
        fn main() {
            let x = 1;
            let kept: &'static u32 = &x;
            println!("{}", kept);
        }
        "#,
        @"
    Error: `x` does not live long enough
       ╭─[ main.rs:3:30 ]
       │
     3 │     let kept: &'static u32 = &x;
       │                              ─┬
       │                               ╰── borrowed value does not live long enough
       │
     5 │ }
       │ ┬
       │ ╰── `x` dropped here while still borrowed
    ───╯
    "
    );
}

#[test]
fn local_borrowed_for_a_variable_declared_with_a_lifetime_of_the_signature() {
    assert_error!(
        r#"
        fn bind<'a>(value: &'a u32) -> u32 {
            let x = 1;
            let mut kept: &'a u32 = value;
            if *kept == 0 {
                kept = &x;
            }
            *kept
        }

        fn main() {
            println!("{}", bind(&1));
        }
        "#,
        @"
    Error: `x` does not live long enough
       ╭─[ main.rs:5:16 ]
       │
     5 │         kept = &x;
       │                ─┬
       │                 ╰── borrowed value does not live long enough
       │
     8 │ }
       │ ┬
       │ ╰── `x` dropped here while still borrowed
    ───╯
    "
    );
}

#[test]
fn lifetimes_that_are_declared_or_implied_to_outlive() {
    assert_output(
        r#"
        struct Pair<'a, 'b: 'a> {
            short: &'a u32,
            long: &'b u32,
        }

        struct Nested<'a, 'b> {
            value: &'a &'b u32,
        }

        struct Holder<'a> {
            value: &'a u32,
        }

        impl<'a> Holder<'a> {
            fn get(&self) -> &'a u32 {
                self.value
            }

            fn borrowed(&self) -> &u32 {
                self.value
            }
        }

        fn declared<'a: 'b, 'b>(x: &'a u32, _y: &'b u32) -> &'b u32 {
            x
        }

        fn declared_in_where<'a, 'b>(x: &'a u32, _y: &'b u32) -> &'b u32
        where
            'a: 'b,
        {
            x
        }

        fn through_another<'a: 'b, 'b: 'c, 'c>(x: &'a u32, _y: &'c u32) -> &'c u32 {
            x
        }

        fn implied_by_reference<'a, 'b>(_x: &'a &'b u32, y: &'b u32) -> &'a u32 {
            y
        }

        fn implied_by_struct<'a, 'b>(pair: Pair<'a, 'b>) -> &'a u32 {
            if *pair.short > 5 {
                pair.short
            } else {
                pair.long
            }
        }

        fn implied_by_field<'a, 'b>(_nested: Nested<'a, 'b>, y: &'b u32) -> &'a u32 {
            y
        }

        static SEVEN: u32 = 7;

        fn from_static<'a>() -> &'a u32 {
            let kept: &'static u32 = &SEVEN;
            kept
        }

        fn annotated<'a>(value: &'a u32) -> &'a u32 {
            let kept: &'a u32 = value;
            kept
        }

        fn main() {
            let (one, two) = (1, 2);
            let holder = Holder { value: &one };
            println!("{} {}", holder.get(), holder.borrowed());
            println!("{} {}", declared(&one, &two), declared_in_where(&one, &two));
            println!("{}", through_another(&one, &two));
            println!("{}", implied_by_reference(&&one, &two));
            println!(
                "{}",
                implied_by_struct(Pair {
                    short: &one,
                    long: &two
                })
            );
            println!("{}", implied_by_field(Nested { value: &&one }, &two));
            println!("{} {}", from_static(), annotated(&one));
        }
        "#,
        "
        1 1
        1 1
        1
        2
        2
        2
        7 1
        ",
    );
}

#[test]
fn elided_return_lifetime_is_not_the_one_of_an_argument_of_type_self() {
    assert_error!(
        r#"
        struct Wrapper<'a> {
            r: &'a u32,
        }

        impl<'a> Wrapper<'a> {
            fn inner(self, _other: &u32) -> &u32 {
                self.r
            }
        }

        fn main() {
            let x = 1;
            println!("{}", Wrapper { r: &x }.inner(&2));
        }
        "#,
        rustc: "explicit lifetime required in the type of `_other`",
        @"
    Error: lifetime may not live long enough
       ╭─[ main.rs:7:9 ]
       │
     7 │         self.r
       │         ───┬──
       │            ╰──── this requires that `'a` must outlive `'1`
    ───╯
    "
    );
}

#[test]
fn elided_return_lifetime_is_the_one_of_the_only_reference_beside_self() {
    assert_output(
        r#"
        struct Wrapper<'a> {
            r: &'a u32,
        }

        impl<'a> Wrapper<'a> {
            fn other(self, other: &u32) -> &u32 {
                let _ = self.r;
                other
            }
        }

        fn main() {
            let y = 2;
            let kept = {
                let x = 1;
                Wrapper { r: &x }.other(&y)
            };
            println!("{}", kept);
        }
        "#,
        "2",
    );
}

#[test]
fn lifetime_left_out_in_the_type_of_a_static_is_static() {
    assert_output(
        r#"
        struct Wrapper<'a> {
            r: &'a u32,
        }

        static WRAPPER: Wrapper = Wrapper { r: &1 };
        const REFERENCE: &u32 = &2;

        fn from_static() -> &'static u32 {
            WRAPPER.r
        }

        fn from_const() -> &'static u32 {
            REFERENCE
        }

        fn main() {
            println!("{} {}", from_static(), from_const());
        }
        "#,
        "1 2",
    );
}
