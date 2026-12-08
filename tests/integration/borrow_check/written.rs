//! Lifetimes written in a body or in a path: in the type of a `let`, after `as`, in generic
//! arguments, and through a type alias.

use crate::{assert_error, runner::assert_output};

#[test]
fn argument_cast_to_static() {
    assert_error!(
        r#"
        fn keep<'a>(value: &'a u32) -> u32 {
            let kept = value as &'static u32;
            *kept
        }

        fn main() {
            println!("{}", keep(&1));
        }
        "#,
        @"
    Error: lifetime may not live long enough
       ╭─[ main.rs:2:16 ]
       │
     2 │     let kept = value as &'static u32;
       │                ──────────┬──────────
       │                          ╰──────────── this requires that `'a` must outlive `'static`
    ───╯
    "
    );
}

#[test]
fn local_borrowed_for_a_cast_to_a_lifetime_of_the_signature() {
    assert_error!(
        r#"
        fn keep<'a>(value: &'a u32) -> u32 {
            let x = 2u32;
            let kept = &x as &'a u32;
            *kept + *value
        }

        fn main() {
            println!("{}", keep(&1));
        }
        "#,
        @"
    Error: `x` does not live long enough
       ╭─[ main.rs:3:16 ]
       │
     3 │     let kept = &x as &'a u32;
       │                ─┬
       │                 ╰── borrowed value does not live long enough
       │
     5 │ }
       │ ┬
       │ ╰── `x` dropped here while still borrowed
    ───╯
    "
    );
}

#[test]
fn argument_passed_for_a_type_argument_written_as_static() {
    assert_error!(
        r#"
        fn same<T>(value: T) -> T {
            value
        }

        fn keep<'a>(value: &'a u32) -> u32 {
            *same::<&'static u32>(value)
        }

        fn main() {
            println!("{}", keep(&1));
        }
        "#,
        @"
    Error: borrowed data escapes outside of function
       ╭─[ main.rs:6:6 ]
       │
     6 │     *same::<&'static u32>(value)
       │      ─────────────┬─────────────
       │                   ╰─────────────── argument requires that `'a` must outlive `'static`
    ───╯
    "
    );
}

#[test]
fn argument_passed_for_a_type_argument_of_the_type_written_as_static() {
    assert_error!(
        r#"
        struct Holder<T>(T);

        impl<T> Holder<T> {
            fn new(value: T) -> Self {
                Holder(value)
            }
        }

        fn keep<'a>(value: &'a u32) -> u32 {
            *Holder::<&'static u32>::new(value).0
        }

        fn main() {
            println!("{}", keep(&1));
        }
        "#,
        @"
    Error: borrowed data escapes outside of function
        ╭─[ main.rs:10:6 ]
        │
     10 │     *Holder::<&'static u32>::new(value).0
        │      ─────────────────┬────────────────
        │                       ╰────────────────── argument requires that `'a` must outlive `'static`
    ────╯
    "
    );
}

#[test]
fn argument_passed_for_a_type_argument_of_a_method_written_as_static() {
    assert_error!(
        r#"
        struct Maker;

        impl Maker {
            fn same<T>(&self, value: T) -> T {
                value
            }
        }

        fn keep<'a>(value: &'a u32) -> u32 {
            *Maker.same::<&'static u32>(value)
        }

        fn main() {
            println!("{}", keep(&1));
        }
        "#,
        @"
    Error: borrowed data escapes outside of function
        ╭─[ main.rs:10:6 ]
        │
     10 │     *Maker.same::<&'static u32>(value)
        │      ────────────────┬────────────────
        │                      ╰────────────────── argument requires that `'a` must outlive `'static`
    ────╯
    "
    );
}

#[test]
fn local_borrowed_for_a_type_argument_written_with_a_lifetime_of_the_signature() {
    assert_error!(
        r#"
        fn same<T>(value: T) -> T {
            value
        }

        fn keep<'a>(value: &'a u32) -> u32 {
            let x = 2;
            *same::<&'a u32>(&x) + *value
        }

        fn main() {
            println!("{}", keep(&1));
        }
        "#,
        @"
    Error: `x` does not live long enough
       ╭─[ main.rs:7:22 ]
       │
     7 │     *same::<&'a u32>(&x) + *value
       │                      ─┬
       │                       ╰── borrowed value does not live long enough
     8 │ }
       │ ┬
       │ ╰── `x` dropped here while still borrowed
    ───╯
    "
    );
}

#[test]
fn closure_argument_written_with_a_lifetime_is_kept_as_static() {
    assert_error!(
        r#"
        fn keep<'a>(value: &'a u32) -> u32 {
            let read = |seen: &'a u32| {
                let kept: &'static u32 = seen;
                *kept
            };
            read(value)
        }

        fn main() {
            println!("{}", keep(&1));
        }
        "#,
        @"
    Error: lifetime may not live long enough
       ╭─[ main.rs:3:34 ]
       │
     3 │         let kept: &'static u32 = seen;
       │                                  ──┬─
       │                                    ╰─── this requires that `'a` must outlive `'static`
    ───╯
    "
    );
}

#[test]
fn closure_returns_its_argument_as_static() {
    assert_error!(
        r#"
        fn keep<'a>(value: &'a u32) -> u32 {
            let read = |seen: &'a u32| -> &'static u32 { seen };
            *read(value)
        }

        fn main() {
            println!("{}", keep(&1));
        }
        "#,
        @"
    Error: lifetime may not live long enough
       ╭─[ main.rs:2:50 ]
       │
     2 │     let read = |seen: &'a u32| -> &'static u32 { seen };
       │                                                  ──┬─
       │                                                    ╰─── this requires that `'a` must outlive `'static`
    ───╯
    "
    );
}

#[test]
fn lifetimes_written_in_a_body_that_hold() {
    assert_output(
        r#"
        extern crate alloc;

        use alloc::vec::Vec;

        static SEVEN: u32 = 7;

        fn same<T>(value: T) -> T {
            value
        }

        trait Count {
            fn count(self) -> usize;
        }

        impl Count for &str {
            fn count(self) -> usize {
                self.len()
            }
        }

        fn names() -> Vec<&'static str> {
            let mut names = Vec::new();
            names.push("one");
            names
        }

        fn longest<'a>(first: &'a str, second: &'a str) -> &'a str {
            if first.len() >= second.len() {
                return first;
            }
            let local = alloc::string::String::from("local");
            // The lifetime of the signature is not the one a call of the same function
            // from inside it uses.
            let _ = longest(second, &local).count();
            second
        }

        fn keep<'a>(value: &'a u32) -> u32 {
            let x = 2;
            // A variable that takes its value from a cast to `'static` is not `'static`.
            let mut kept = &SEVEN as &'static u32;
            let mut total = *kept;
            kept = &x;
            total += *kept;
            // Neither is one that takes it from a call with a type argument.
            let mut passed = same::<&'static u32>(&SEVEN);
            total += *passed;
            passed = &x;
            total += *passed;
            total += *same::<&'a u32>(value) + *(value as &'a u32);
            total += *<&'a u32 as Clone>::clone(&value) - 1;
            let mut all = Vec::<&'static u32>::new();
            all.push(value);
            let read = |seen: &'a u32| -> &'a u32 { seen };
            total += *read(value) + all.len() as u32;
            // A type argument that is worked out from a `'static` value takes a shorter
            // borrow as well.
            let local = alloc::string::String::from("one");
            if names().contains(&local.as_str()) {
                total += 100;
            }
            total
        }

        fn main() {
            println!("{}", keep(&1));
            println!("{}", longest("first", "second"));
        }
        "#,
        "
        122
        second
        ",
    );
}

#[test]
fn local_borrowed_for_a_lifetime_argument_of_a_type_alias() {
    assert_error!(
        r#"
        type Ref<'a> = &'a u32;

        fn main() {
            let x = 1;
            let kept: Ref<'static> = &x;
            println!("{}", kept);
        }
        "#,
        @"
    Error: `x` does not live long enough
       ╭─[ main.rs:5:30 ]
       │
     5 │     let kept: Ref<'static> = &x;
       │                              ─┬
       │                               ╰── borrowed value does not live long enough
       │
     7 │ }
       │ ┬
       │ ╰── `x` dropped here while still borrowed
    ───╯
    "
    );
}

#[test]
fn lifetime_arguments_of_a_type_alias_in_a_signature() {
    assert_error!(
        r#"
        type Ref<'a> = &'a u32;

        fn second<'a, 'b>(_x: Ref<'a>, y: Ref<'b>) -> Ref<'a> {
            y
        }

        fn main() {
            println!("{}", second(&1, &2));
        }
        "#,
        @"
    Error: lifetime may not live long enough
       ╭─[ main.rs:4:5 ]
       │
     4 │     y
       │     ┬
       │     ╰── this requires that `'b` must outlive `'a`
    ───╯
    "
    );
}

#[test]
fn lifetime_arguments_of_a_type_alias_are_the_ones_it_is_given() {
    assert_output(
        r#"
        type Pair<'a, 'b> = (&'a u32, &'b u32);

        fn first<'a, 'b>(pair: Pair<'a, 'b>) -> &'a u32 {
            pair.0
        }

        fn main() {
            let x = 1;
            let kept = {
                let y = 2;
                first((&x, &y))
            };
            println!("{}", kept);
        }
        "#,
        "1",
    );
}

#[test]
fn local_borrowed_for_a_lifetime_argument_of_a_function() {
    assert_error!(
        r#"
        fn hold<'a, T: 'a>(value: T) -> T {
            value
        }

        fn main() {
            let x = 1;
            let held = hold::<'static, &u32>(&x);
            println!("{}", held);
        }
        "#,
        @"
    Error: `x` does not live long enough
       ╭─[ main.rs:7:38 ]
       │
     7 │     let held = hold::<'static, &u32>(&x);
       │                                      ─┬
       │                                       ╰── borrowed value does not live long enough
       │
     9 │ }
       │ ┬
       │ ╰── `x` dropped here while still borrowed
    ───╯
    "
    );
}

#[test]
fn local_borrowed_for_the_only_argument_of_a_function_that_is_written() {
    assert_error!(
        r#"
        fn hold<'a, T: 'a>(value: T) -> T {
            value
        }

        fn main() {
            let x = 1;
            let held = hold::<'static>(&x);
            println!("{}", held);
        }
        "#,
        @"
    Error: `x` does not live long enough
       ╭─[ main.rs:7:32 ]
       │
     7 │     let held = hold::<'static>(&x);
       │                                ─┬
       │                                 ╰── borrowed value does not live long enough
       │
     9 │ }
       │ ┬
       │ ╰── `x` dropped here while still borrowed
    ───╯
    "
    );
}

#[test]
fn local_borrowed_for_a_lifetime_argument_of_a_method() {
    assert_error!(
        r#"
        struct Holder;

        impl Holder {
            fn hold<'a, T: 'a>(&self, value: T) -> T {
                value
            }
        }

        fn main() {
            let x = 1;
            let held = Holder.hold::<'static, &u32>(&x);
            println!("{}", held);
        }
        "#,
        @"
    Error: `x` does not live long enough
        ╭─[ main.rs:11:45 ]
        │
     11 │     let held = Holder.hold::<'static, &u32>(&x);
        │                                             ─┬
        │                                              ╰── borrowed value does not live long enough
        │
     13 │ }
        │ ┬
        │ ╰── `x` dropped here while still borrowed
    ────╯
    "
    );
}

#[test]
fn lifetime_argument_of_a_function_that_is_declared_around_the_call() {
    assert_output(
        r#"
        fn hold<'a, T: 'a>(value: T) -> T {
            value
        }

        fn first<'a>(x: &'a u32) -> &'a u32 {
            hold::<'a, &u32>(x)
        }

        fn main() {
            let x = 1;
            println!("{}", first(&x));
        }
        "#,
        "1",
    );
}

#[test]
fn type_written_for_a_pattern_is_what_the_value_it_takes_apart_has() {
    assert_error!(
        r#"
        fn first<'a>(pair: (&'a u32, u32)) -> u32 {
            let (kept, _): (&'static u32, u32) = pair;
            *kept
        }

        fn main() {
            println!("{}", first((&1, 2)));
        }
        "#,
        @"
    Error: lifetime may not live long enough
       ╭─[ main.rs:2:20 ]
       │
     2 │     let (kept, _): (&'static u32, u32) = pair;
       │                    ─────────┬─────────
       │                             ╰─────────── this requires that `'a` must outlive `'static`
    ───╯
    "
    );
}

#[test]
fn type_written_for_a_pattern_keeps_a_temporary_borrowed() {
    assert_error!(
        r#"
        fn main() {
            let x = 5;
            let (kept, _): (&'static u32, u32) = (&x, 1);
            println!("{}", kept);
        }
        "#,
        @"
    Error: `x` does not live long enough
       ╭─[ main.rs:3:43 ]
       │
     3 │     let (kept, _): (&'static u32, u32) = (&x, 1);
       │                                           ─┬
       │                                            ╰── borrowed value does not live long enough
       │
     5 │ }
       │ ┬
       │ ╰── `x` dropped here while still borrowed
    ───╯
    "
    );
}

#[test]
fn lifetimes_written_for_a_pattern_and_after_as_that_hold() {
    assert_output(
        r#"
        fn first<'a>(pair: (&'a u32, u32)) -> u32 {
            let (kept, _): (&'a u32, u32) = pair;
            let (other, _): (&u32, u32) = (&7, 1);
            *kept + *other
        }

        fn pick<'a>(value: &'a u32) -> &'a u32 {
            let kept = value as &'a u32;
            kept
        }

        fn main() {
            println!("{}", first((&1, 2)));
            println!("{}", pick(&3));
        }
        "#,
        "
        8
        3
        ",
    );
}

#[test]
fn lifetime_written_for_the_type_a_function_is_named_through_is_kept() {
    assert_error!(
        r#"
        struct Wrapper<'a> {
            r: &'a u32,
        }

        impl<'a> Wrapper<'a> {
            fn new(r: &'a u32) -> Self {
                Wrapper { r }
            }
        }

        fn main() {
            let x = 1;
            let wrapper = Wrapper::<'static>::new(&x);
            println!("{}", wrapper.r);
        }
        "#,
        @"
    Error: `x` does not live long enough
        ╭─[ main.rs:13:43 ]
        │
     13 │     let wrapper = Wrapper::<'static>::new(&x);
        │                                           ─┬
        │                                            ╰── borrowed value does not live long enough
        │
     15 │ }
        │ ┬
        │ ╰── `x` dropped here while still borrowed
    ────╯
    "
    );
}

#[test]
fn function_named_through_self_is_of_the_type_self_is() {
    assert_error!(
        r#"
        struct Wrapper<'a> {
            r: &'a u32,
        }

        impl<'a> Wrapper<'a> {
            fn new(r: &'a u32) -> Self {
                Wrapper { r }
            }

            fn other<'b>(&self, r: &'b u32) -> Wrapper<'b> {
                Self::new(r)
            }
        }

        fn main() {
            let x = 1;
            let y = 2;
            println!("{}", Wrapper::new(&x).other(&y).r);
        }
        "#,
        @"
    Error: lifetime may not live long enough
        ╭─[ main.rs:11:9 ]
        │
     11 │         Self::new(r)
        │         ──────┬─────
        │               ╰─────── this requires that `'a` must outlive `'b`
    ────╯
    "
    );
}

#[test]
fn lifetime_written_for_the_self_type_of_a_trait_method_is_kept() {
    assert_error!(
        r#"
        trait Keep {
            fn keep(self) -> Self;
        }

        impl<'a> Keep for &'a u32 {
            fn keep(self) -> Self {
                self
            }
        }

        fn main() {
            let x = 1;
            let kept = <&'static u32 as Keep>::keep(&x);
            println!("{}", kept);
        }
        "#,
        @"
    Error: `x` does not live long enough
        ╭─[ main.rs:13:45 ]
        │
     13 │     let kept = <&'static u32 as Keep>::keep(&x);
        │                                             ─┬
        │                                              ╰── borrowed value does not live long enough
        │
     15 │ }
        │ ┬
        │ ╰── `x` dropped here while still borrowed
    ────╯
    "
    );
}

#[test]
fn lifetimes_written_where_a_function_is_named_that_hold() {
    assert_output(
        r#"
        extern crate alloc;

        use alloc::vec::Vec;

        struct Wrapper<'a> {
            r: &'a u32,
        }

        impl<'a> Wrapper<'a> {
            fn new(r: &'a u32) -> Self {
                Wrapper { r }
            }

            fn again(&self) -> Self {
                Self::new(self.r)
            }
        }

        trait Keep {
            fn keep(self) -> Self;
        }

        impl<'a> Keep for &'a u32 {
            fn keep(self) -> Self {
                self
            }
        }

        fn first<'a>(value: &'a u32) -> &'a u32 {
            let mut values = Vec::<&'a u32>::new();
            values.push(<&'a u32 as Keep>::keep(value));
            let wrapper = <Wrapper<'a>>::new(values[0]);
            wrapper.again().r
        }

        fn main() {
            let x = 1;
            println!("{}", first(&x));
        }
        "#,
        "1",
    );
}
