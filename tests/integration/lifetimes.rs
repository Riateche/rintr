//! Tests for the two things checked about lifetimes as such: one that is used has to be
//! declared, and one that cannot be left out has to be written. Both are checked where a type
//! or a bound is parsed, so only for code that is used.

use crate::{assert_error, runner::assert_output};

#[test]
fn undeclared_lifetime_in_signature() {
    assert_error!(
        r#"
        fn first(x: &'a u8) -> u8 {
            *x
        }

        fn main() {
            println!("{}", first(&1));
        }
        "#,
        @"
    Error: use of undeclared lifetime name `'a`
       ╭─[ main.rs:1:14 ]
       │
     1 │ fn first(x: &'a u8) -> u8 {
       │              ─┬
       │               ╰── undeclared lifetime
    ───╯
    "
    );
}

#[test]
fn undeclared_lifetime_in_field() {
    assert_error!(
        r#"
        struct S {
            r: &'a u8,
        }

        fn main() {
            let s = S { r: &1 };
            println!("{}", s.r);
        }
        "#,
        @"
    Error: use of undeclared lifetime name `'a`
       ╭─[ main.rs:2:9 ]
       │
     2 │     r: &'a u8,
       │         ─┬
       │          ╰── undeclared lifetime
    ───╯
    "
    );
}

#[test]
fn undeclared_lifetime_in_body() {
    assert_error!(
        r#"
        fn main() {
            let x = 1;
            let r: &'a u8 = &x;
            println!("{}", r);
        }
        "#,
        @"
    Error: use of undeclared lifetime name `'a`
       ╭─[ main.rs:3:13 ]
       │
     3 │     let r: &'a u8 = &x;
       │             ─┬
       │              ╰── undeclared lifetime
    ───╯
    "
    );
}

#[test]
fn undeclared_lifetime_in_impl_header() {
    assert_error!(
        r#"
        struct S<'a> {
            r: &'a u8,
        }

        impl S<'b> {
            fn get(&self) -> u8 {
                *self.r
            }
        }

        fn main() {
            let s = S { r: &1 };
            println!("{}", s.get());
        }
        "#,
        rustc: "use of undeclared lifetime name `'b`",
        @r#"
    Error: no method `get` found for struct `crate::S` in the current scope
        ╭─[ main.rs:13:22 ]
        │
     13 │     println!("{}", s.get());
        │                      ─┬─
        │                       ╰─── unresolved name
        │
        ├─[ main.rs:13:22 ]
        │
      5 │ impl S<'b> {
        │ ──┬─   ─┬
        │   ╰──────── note: this impl failed to parse
        │         │
        │         ╰── use of undeclared lifetime name `'b`
    ────╯
    "#
    );
}

#[test]
fn lifetime_of_for_ends_with_the_type() {
    assert_error!(
        r#"
        fn apply(f: for<'a> fn(&'a u8) -> u8, x: &'a u8) -> u8 {
            f(x)
        }

        fn read(x: &u8) -> u8 {
            *x
        }

        fn main() {
            println!("{}", apply(read, &1));
        }
        "#,
        @"
    Error: use of undeclared lifetime name `'a`
       ╭─[ main.rs:1:43 ]
       │
     1 │ fn apply(f: for<'a> fn(&'a u8) -> u8, x: &'a u8) -> u8 {
       │                                           ─┬
       │                                            ╰── undeclared lifetime
    ───╯
    "
    );
}

#[test]
fn label_is_not_a_lifetime() {
    assert_error!(
        r#"
        fn main() {
            let x = 1;
            'a: loop {
                let r: &'a u8 = &x;
                println!("{}", r);
                break 'a;
            }
        }
        "#,
        @"
    Error: use of undeclared lifetime name `'a`
       ╭─[ main.rs:4:17 ]
       │
     4 │         let r: &'a u8 = &x;
       │                 ─┬
       │                  ╰── undeclared lifetime
    ───╯
    "
    );
}

#[test]
fn undeclared_lifetime_in_bound() {
    assert_error!(
        r#"
        fn keep<T: 'a>(x: T) -> T {
            x
        }

        fn main() {
            println!("{}", keep(1));
        }
        "#,
        @"
    Error: use of undeclared lifetime name `'a`
       ╭─[ main.rs:1:12 ]
       │
     1 │ fn keep<T: 'a>(x: T) -> T {
       │            ─┬
       │             ╰── undeclared lifetime
    ───╯
    "
    );
}

#[test]
fn undeclared_lifetime_in_where_clause() {
    assert_error!(
        r#"
        fn first<'a>(x: &'a u8) -> &'a u8
        where
            'a: 'b,
        {
            x
        }

        fn main() {
            println!("{}", first(&1));
        }
        "#,
        @"
    Error: use of undeclared lifetime name `'b`
       ╭─[ main.rs:3:9 ]
       │
     3 │     'a: 'b,
       │         ─┬
       │          ╰── undeclared lifetime
    ───╯
    "
    );
}

#[test]
fn undeclared_lifetime_argument() {
    assert_error!(
        r#"
        struct S<'a> {
            r: &'a u8,
        }

        fn read(s: S<'b>) -> u8 {
            *s.r
        }

        fn main() {
            println!("{}", read(S { r: &1 }));
        }
        "#,
        @"
    Error: use of undeclared lifetime name `'b`
       ╭─[ main.rs:5:14 ]
       │
     5 │ fn read(s: S<'b>) -> u8 {
       │              ─┬
       │               ╰── undeclared lifetime
    ───╯
    "
    );
}

#[test]
fn missing_lifetime_in_struct_field() {
    assert_error!(
        r#"
        struct S {
            r: &u8,
        }

        fn main() {
            let s = S { r: &1 };
            println!("{}", s.r);
        }
        "#,
        @"
    Error: missing lifetime specifier
       ╭─[ main.rs:2:8 ]
       │
     2 │     r: &u8,
       │        ─┬─
       │         ╰─── expected named lifetime parameter
    ───╯
    "
    );
}

#[test]
fn missing_lifetime_in_variant_field() {
    assert_error!(
        r#"
        enum E {
            A(u8),
            B { r: Option<&u8> },
        }

        fn main() {
            let e = E::A(1);
            if let E::A(n) = e {
                println!("{}", n);
            }
        }
        "#,
        @"
    Error: missing lifetime specifier
       ╭─[ main.rs:3:12 ]
       │
     3 │     B { r: Option<&u8> },
       │            ─────┬─────
       │                 ╰─────── expected named lifetime parameter
    ───╯
    "
    );
}

#[test]
fn missing_lifetime_in_return_type_without_arguments() {
    assert_error!(
        r#"
        fn make() -> &u8 {
            &1
        }

        fn main() {
            println!("{}", make());
        }
        "#,
        @"
    Error: missing lifetime specifier
       ╭─[ main.rs:1:14 ]
       │
     1 │ fn make() -> &u8 {
       │              ─┬─
       │               ╰─── expected named lifetime parameter
    ───╯
    "
    );
}

#[test]
fn missing_lifetime_in_return_type_with_two_candidates() {
    assert_error!(
        r#"
        fn pick(a: &u8, b: &u8) -> &u8 {
            if *a > *b { a } else { b }
        }

        fn main() {
            println!("{}", pick(&1, &2));
        }
        "#,
        @"
    Error: missing lifetime specifier
       ╭─[ main.rs:1:28 ]
       │
     1 │ fn pick(a: &u8, b: &u8) -> &u8 {
       │                            ─┬─
       │                             ╰─── expected named lifetime parameter
    ───╯
    "
    );
}

#[test]
fn declared_lifetimes_are_found() {
    assert_output(
        r#"
        struct Holder<'h> {
            r: &'h u8,
            callback: fn(&u8) -> &u8,
            other: for<'x> fn(&'x u8, &u8) -> &'x u8,
        }

        impl<'h> Holder<'h> {
            fn get<'s>(&'s self, _unused: &'_ u8) -> &'h u8 {
                self.r
            }

            fn longest<'a>(&self, a: &'a u8, b: &'a u8) -> &'a u8 {
                if *a > *b { a } else { b }
            }
        }

        trait Named<'n> {
            fn name(&self) -> &'n str;
        }

        impl<'n> Named<'n> for Holder<'n> {
            fn name(&self) -> &'n str {
                "holder"
            }
        }

        static GREETING: &'static str = "hello";

        fn identity(x: &u8) -> &u8 {
            x
        }

        fn first<'x>(a: &'x u8, _b: &u8) -> &'x u8 {
            a
        }

        fn bounded<'long: 'short, 'short, T: 'long + Copy>(x: &'long T) -> &'short T
        where
            'long: 'short,
            T: 'short,
        {
            x
        }

        fn main() {
            let one = 1;
            let two = 2;
            let holder = Holder {
                r: &one,
                callback: identity,
                other: first,
            };
            let annotated: &'static str = GREETING;
            let mut count = 0;
            'outer: loop {
                loop {
                    count += 1;
                    if count == 3 {
                        break 'outer;
                    }
                    continue 'outer;
                }
            }
            println!("{} {}", holder.get(&two), holder.longest(&one, &two));
            println!("{} {}", (holder.callback)(&two), (holder.other)(&one, &two));
            println!("{} {} {}", holder.name(), annotated, count);
            println!("{}", bounded(&one));
        }
        "#,
        "
        1 2
        2 1
        holder hello 3
        1
        ",
    );
}

#[test]
fn return_lifetime_can_come_from_an_argument_that_is_not_a_reference() {
    assert_output(
        r#"
        struct Wrapper<'a> {
            r: &'a u8,
        }

        fn unwrap(wrapper: Wrapper) -> &u8 {
            wrapper.r
        }

        struct Owner {
            value: u8,
        }

        impl Owner {
            fn get(&self, _a: &u8, _b: &u8) -> &u8 {
                &self.value
            }
        }

        fn main() {
            let one = 1;
            let owner = Owner { value: 2 };
            println!("{} {}", unwrap(Wrapper { r: &one }), owner.get(&one, &one));
        }
        "#,
        "1 2",
    );
}

#[test]
fn missing_lifetime_argument_in_struct_field() {
    assert_error!(
        r#"
        struct Wrapper<'a> {
            r: &'a u8,
        }

        struct Outer {
            wrapper: Wrapper<'_>,
        }

        fn main() {
            let outer = Outer {
                wrapper: Wrapper { r: &1 },
            };
            println!("{}", outer.wrapper.r);
        }
        "#,
        @"
    Error: missing lifetime specifier
       ╭─[ main.rs:6:14 ]
       │
     6 │     wrapper: Wrapper<'_>,
       │              ─────┬─────
       │                   ╰─────── expected named lifetime parameter
    ───╯
    "
    );
}

#[test]
fn missing_lifetime_argument_in_return_type_without_arguments() {
    assert_error!(
        r#"
        struct Wrapper<'a> {
            r: &'a u8,
        }

        fn make() -> Wrapper<'_> {
            Wrapper { r: &1 }
        }

        fn main() {
            println!("{}", make().r);
        }
        "#,
        @"
    Error: missing lifetime specifier
       ╭─[ main.rs:5:14 ]
       │
     5 │ fn make() -> Wrapper<'_> {
       │              ─────┬─────
       │                   ╰─────── expected named lifetime parameter
    ───╯
    "
    );
}

#[test]
fn missing_lifetime_with_a_reference_and_a_lifetime_argument_to_choose_from() {
    assert_error!(
        r#"
        struct Wrapper<'a> {
            r: &'a u8,
        }

        fn pick(wrapper: Wrapper<'_>, _other: &u8) -> &u8 {
            wrapper.r
        }

        fn main() {
            println!("{}", pick(Wrapper { r: &1 }, &2));
        }
        "#,
        @"
    Error: missing lifetime specifier
       ╭─[ main.rs:5:47 ]
       │
     5 │ fn pick(wrapper: Wrapper<'_>, _other: &u8) -> &u8 {
       │                                               ─┬─
       │                                                ╰─── expected named lifetime parameter
    ───╯
    "
    );
}

#[test]
fn lifetime_argument_can_be_left_out_like_that_of_a_reference() {
    assert_output(
        r#"
        struct Wrapper<'a> {
            r: &'a u8,
        }

        fn wrap(r: &u8) -> Wrapper<'_> {
            Wrapper { r }
        }

        fn rewrap(wrapper: Wrapper) -> Wrapper {
            Wrapper { r: wrapper.r }
        }

        impl Wrapper<'_> {
            fn again(&self) -> Wrapper<'_> {
                Wrapper { r: self.r }
            }
        }

        fn main() {
            let one = 1;
            println!("{}", rewrap(wrap(&one)).again().r);
        }
        "#,
        "1",
    );
}

#[test]
fn too_few_lifetime_arguments() {
    assert_error!(
        r#"
        struct Pair<'a, 'b> {
            first: &'a u8,
            second: &'b u8,
        }

        fn first<'a>(pair: Pair<'a>) -> &'a u8 {
            pair.first
        }

        fn main() {
            let pair = Pair {
                first: &1,
                second: &2,
            };
            println!("{}", first(pair));
        }
        "#,
        rustc: "struct takes 2 lifetime arguments but 1 lifetime argument was supplied",
        @"
    Error: expected 2 lifetime arguments, provided 1
       ╭─[ main.rs:6:24 ]
       │
     6 │ fn first<'a>(pair: Pair<'a>) -> &'a u8 {
       │                        ──┬─
       │                          ╰─── invalid number of lifetime arguments
    ───╯
    "
    );
}

#[test]
fn too_many_lifetime_arguments() {
    assert_error!(
        r#"
        struct Wrapper<'a> {
            r: &'a u8,
        }

        fn unwrap<'a>(wrapper: Wrapper<'a, 'a>) -> &'a u8 {
            wrapper.r
        }

        fn main() {
            println!("{}", unwrap(Wrapper { r: &1 }));
        }
        "#,
        rustc: "struct takes 1 lifetime argument but 2 lifetime arguments were supplied",
        @"
    Error: expected 1 lifetime argument, provided 2
       ╭─[ main.rs:5:31 ]
       │
     5 │ fn unwrap<'a>(wrapper: Wrapper<'a, 'a>) -> &'a u8 {
       │                               ────┬───
       │                                   ╰───── invalid number of lifetime arguments
    ───╯
    "
    );
}

#[test]
fn lifetime_argument_for_a_type_without_lifetime_parameters() {
    assert_error!(
        r#"
        struct Plain<T> {
            value: T,
        }

        fn get<'a>(plain: Plain<'a, u8>) -> u8 {
            plain.value
        }

        fn main() {
            println!("{}", get(Plain { value: 1 }));
        }
        "#,
        rustc: "struct takes 0 lifetime arguments but 1 lifetime argument was supplied",
        @"
    Error: expected 0 lifetime arguments, provided 1
       ╭─[ main.rs:5:24 ]
       │
     5 │ fn get<'a>(plain: Plain<'a, u8>) -> u8 {
       │                        ────┬───
       │                            ╰───── invalid number of lifetime arguments
    ───╯
    "
    );
}

#[test]
fn too_many_lifetime_arguments_for_a_trait() {
    assert_error!(
        r#"
        trait Source<'a> {
            fn get(&self) -> &'a u8;
        }

        fn read<'a, S: Source<'a, 'a>>(source: &S) -> &'a u8 {
            source.get()
        }

        impl<'a> Source<'a> for &'a u8 {
            fn get(&self) -> &'a u8 {
                self
            }
        }

        fn main() {
            println!("{}", read(&&1));
        }
        "#,
        rustc: "trait takes 1 lifetime argument but 2 lifetime arguments were supplied",
        @"
    Error: expected 1 lifetime argument, provided 2
       ╭─[ main.rs:5:22 ]
       │
     5 │ fn read<'a, S: Source<'a, 'a>>(source: &S) -> &'a u8 {
       │                      ────┬───
       │                          ╰───── invalid number of lifetime arguments
    ───╯
    "
    );
}

#[test]
fn too_few_lifetime_arguments_for_a_type_alias() {
    assert_error!(
        r#"
        type Both<'a, 'b> = (&'a u8, &'b u8);

        fn first<'a>(both: Both<'a>) -> &'a u8 {
            both.0
        }

        fn main() {
            println!("{}", first((&1, &2)));
        }
        "#,
        rustc: "type alias takes 2 lifetime arguments but 1 lifetime argument was supplied",
        @"
    Error: expected 2 lifetime arguments, provided 1
       ╭─[ main.rs:3:24 ]
       │
     3 │ fn first<'a>(both: Both<'a>) -> &'a u8 {
       │                        ──┬─
       │                          ╰─── invalid number of lifetime arguments
    ───╯
    "
    );
}

#[test]
fn missing_lifetime_with_a_receiver_taken_by_value() {
    assert_error!(
        r#"
        struct Wrapper<'a> {
            r: &'a u8,
        }

        impl<'a> Wrapper<'a> {
            fn get(self) -> &u8 {
                self.r
            }
        }

        fn main() {
            println!("{}", Wrapper { r: &1 }.get());
        }
        "#,
        rustc: "missing lifetime specifier",
        @r#"
    Error: no method `get` found for struct `crate::Wrapper` in the current scope
        ╭─[ main.rs:12:38 ]
        │
     12 │     println!("{}", Wrapper { r: &1 }.get());
        │                                      ─┬─
        │                                       ╰─── unresolved name
        │
        ├─[ main.rs:12:38 ]
        │
      6 │     fn get(self) -> &u8 {
        │        ─┬─          ─┬─
        │         ╰──────────────── method `get` is unavailable:
        │                      │
        │                      ╰─── missing lifetime specifier
    ────╯
    "#
    );
}

#[test]
fn missing_lifetime_with_an_argument_of_type_self() {
    assert_error!(
        r#"
        struct Wrapper<'a> {
            r: &'a u8,
        }

        impl<'a> Wrapper<'a> {
            fn of(wrapper: Self) -> &u8 {
                wrapper.r
            }
        }

        fn main() {
            println!("{}", Wrapper::of(Wrapper { r: &1 }));
        }
        "#,
        rustc: "missing lifetime specifier",
        @r#"
    Error: cannot find `of` in `crate::Wrapper`
        ╭─[ main.rs:12:29 ]
        │
     12 │     println!("{}", Wrapper::of(Wrapper { r: &1 }));
        │                             ─┬
        │                              ╰── not found
        │
        ├─[ main.rs:12:29 ]
        │
      6 │     fn of(wrapper: Self) -> &u8 {
        │        ─┬                   ─┬─
        │         ╰──────────────────────── method `of` is unavailable:
        │                              │
        │                              ╰─── missing lifetime specifier
    ────╯
    "#
    );
}

#[test]
fn missing_lifetime_with_two_trait_objects_to_choose_from() {
    assert_error!(
        r#"
        trait Number {
            fn number(&self) -> &u8;
        }

        impl Number for u8 {
            fn number(&self) -> &u8 {
                self
            }
        }

        fn pick(first: &dyn Number, _second: &dyn Number) -> &u8 {
            first.number()
        }

        fn main() {
            println!("{}", pick(&1, &2));
        }
        "#,
        @"
    Error: missing lifetime specifier
        ╭─[ main.rs:11:54 ]
        │
     11 │ fn pick(first: &dyn Number, _second: &dyn Number) -> &u8 {
        │                                                      ─┬─
        │                                                       ╰─── expected named lifetime parameter
    ────╯
    "
    );
}

#[test]
fn missing_lifetime_with_an_impl_trait_argument_without_lifetimes() {
    assert_error!(
        r#"
        trait Number {
            fn number(&self) -> u8;
        }

        impl Number for u8 {
            fn number(&self) -> u8 {
                *self
            }
        }

        fn pick(_first: impl Number) -> &u8 {
            &1
        }

        fn main() {
            println!("{}", pick(1));
        }
        "#,
        @"
    Error: missing lifetime specifier
        ╭─[ main.rs:11:33 ]
        │
     11 │ fn pick(_first: impl Number) -> &u8 {
        │                                 ─┬─
        │                                  ╰─── expected named lifetime parameter
    ────╯
    "
    );
}

#[test]
fn missing_lifetime_with_a_type_alias_that_hides_a_static_reference() {
    assert_error!(
        r#"
        type Fixed = &'static u8;

        fn same(fixed: Fixed) -> &u8 {
            fixed
        }

        fn main() {
            println!("{}", same(&1));
        }
        "#,
        @"
    Error: missing lifetime specifier
       ╭─[ main.rs:3:26 ]
       │
     3 │ fn same(fixed: Fixed) -> &u8 {
       │                          ─┬─
       │                           ╰─── expected named lifetime parameter
    ───╯
    "
    );
}

#[test]
fn elided_return_lifetime_comes_from_what_the_arguments_write() {
    assert_output(
        r#"
        struct Wrapper<'a> {
            r: &'a u8,
        }

        trait Source<'a> {
            fn get(&self) -> &'a u8;
        }

        impl<'a> Source<'a> for Wrapper<'a> {
            fn get(&self) -> &'a u8 {
                self.r
            }
        }

        impl Wrapper<'_> {
            fn typed_receiver(self: &Self, _other: &u8) -> &u8 {
                self.r
            }
        }

        fn hidden(wrapper: Wrapper) -> &u8 {
            wrapper.r
        }

        fn from_trait_object<'a>(source: &'a dyn Source<'a>) -> &u8 {
            source.get()
        }

        fn from_static(fixed: &'static u8) -> &u8 {
            fixed
        }

        fn main() {
            let one = 1;
            println!("{}", Wrapper { r: &one }.typed_receiver(&2));
            println!("{}", hidden(Wrapper { r: &one }));
            println!("{}", from_trait_object(&Wrapper { r: &one }));
            println!("{}", from_static(&1));
        }
        "#,
        "
        1
        1
        1
        1
        ",
    );
}

#[test]
fn lifetime_of_an_impl_trait_argument_is_not_one_to_return() {
    assert_error!(
        r#"
        trait Source<'a> {
            fn get(&self) -> &'a u8;
        }

        impl<'a> Source<'a> for &'a u8 {
            fn get(&self) -> &'a u8 {
                self
            }
        }

        fn read<'a>(source: impl Source<'a>) -> &u8 {
            source.get()
        }

        fn main() {
            println!("{}", read(&1));
        }
        "#,
        @"
    Error: missing lifetime specifier
        ╭─[ main.rs:11:41 ]
        │
     11 │ fn read<'a>(source: impl Source<'a>) -> &u8 {
        │                                         ─┬─
        │                                          ╰─── expected named lifetime parameter
    ────╯
    "
    );
}

#[test]
fn const_argument_written_like_a_type_has_no_lifetime() {
    assert_output(
        r#"
        struct Buffer<const N: usize> {
            bytes: [u8; N],
        }

        fn first<const N: usize>(buffer: &Buffer<N>) -> &u8 {
            &buffer.bytes[0]
        }

        fn main() {
            println!("{}", first(&Buffer { bytes: [7, 8] }));
        }
        "#,
        "7",
    );
}

#[test]
fn missing_lifetime_with_const_arguments_among_the_types() {
    assert_error!(
        r#"
        struct Buffer<const N: usize> {
            bytes: [u8; N],
        }

        fn first<const N: usize>(buffer: &Buffer<N>, _other: &Buffer<N>) -> &u8 {
            &buffer.bytes[0]
        }

        fn main() {
            let buffer = Buffer { bytes: [7, 8] };
            println!("{}", first(&buffer, &buffer));
        }
        "#,
        @"
    Error: missing lifetime specifier
       ╭─[ main.rs:5:69 ]
       │
     5 │ fn first<const N: usize>(buffer: &Buffer<N>, _other: &Buffer<N>) -> &u8 {
       │                                                                     ─┬─
       │                                                                      ╰─── expected named lifetime parameter
    ───╯
    "
    );
}

#[test]
fn lifetime_parameter_after_a_type_parameter() {
    assert_error!(
        r#"
        struct Wrapper<T, 'a> {
            value: &'a T,
        }

        fn main() {
            let wrapper = Wrapper { value: &1 };
            println!("{}", wrapper.value);
        }
        "#,
        @"
    Error: lifetime parameters must be declared prior to type and const parameters
       ╭─[ main.rs:1:19 ]
       │
     1 │ struct Wrapper<T, 'a> {
       │                   ─┬
       │                    ╰── move this before the type and const parameters
    ───╯
    "
    );
}

#[test]
fn impl_header_cannot_leave_out_the_lifetimes_of_its_type() {
    assert_error!(
        r#"
        struct Wrapper<'a> {
            r: &'a u32,
        }

        impl Wrapper {
            fn get(&self) -> u32 {
                *self.r
            }
        }

        fn main() {
            println!("{}", Wrapper { r: &1 }.get());
        }
        "#,
        @"
    Error: implicit elided lifetime not allowed here
       ╭─[ main.rs:5:6 ]
       │
     5 │ impl Wrapper {
       │      ───┬───
       │         ╰───── expected lifetime parameter
    ───╯
    "
    );
}

#[test]
fn impl_header_cannot_leave_out_the_lifetimes_of_its_trait() {
    assert_error!(
        r#"
        struct Wrapper<'a> {
            r: &'a u32,
        }

        trait Source<'a> {
            fn get(&self) -> &'a u32;
        }

        impl Source for Wrapper<'_> {
            fn get(&self) -> &u32 {
                self.r
            }
        }

        fn main() {
            println!("{}", Wrapper { r: &1 }.get());
        }
        "#,
        @"
    Error: implicit elided lifetime not allowed here
       ╭─[ main.rs:9:6 ]
       │
     9 │ impl Source for Wrapper<'_> {
       │      ───┬──
       │         ╰──── expected lifetime parameter
    ───╯
    "
    );
}

#[test]
fn impl_header_can_leave_out_a_lifetime_where_one_is_written() {
    assert_output(
        r#"
        struct Wrapper<'a> {
            r: &'a u32,
        }

        trait Source<'a> {
            fn get(&self) -> u32;
        }

        impl Source<'_> for Wrapper<'_> {
            fn get(&self) -> u32 {
                *self.r
            }
        }

        impl Source<'_> for &u32 {
            fn get(&self) -> u32 {
                **self
            }
        }

        fn main() {
            let two: u32 = 2;
            println!("{} {}", Wrapper { r: &1 }.get(), (&two).get());
        }
        "#,
        "1 2",
    );
}
