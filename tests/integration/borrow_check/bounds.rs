//! Lifetimes that come with traits: associated types, lifetime bounds a callee declares
//! or implies, traits with lifetime parameters, and `impl`s written for `'static`.

use crate::{assert_error, runner::assert_output};

#[test]
fn item_of_an_iterator_keeps_the_collection_borrowed() {
    assert_error!(
        r#"
        extern crate alloc;

        use alloc::vec::Vec;

        fn main() {
            let mut values = Vec::new();
            values.push(1);
            let first = values.iter().next();
            values.push(2);
            println!("{}", first.unwrap());
        }
        "#,
        @r#"
    Error: cannot borrow `values` as mutable because it is also borrowed as immutable
        ╭─[ main.rs:9:5 ]
        │
      9 │     values.push(2);
        │     ───┬──
        │        ╰──── mutable borrow occurs here
        │
        ├─[ main.rs:9:5 ]
        │
      8 │     let first = values.iter().next();
        │                 ───┬──
        │                    ╰──── immutable borrow occurs here
        │
     10 │     println!("{}", first.unwrap());
        │                    ──┬──
        │                      ╰──── immutable borrow later used here
    ────╯
    "#
    );
}

#[test]
fn indexed_element_keeps_the_collection_borrowed() {
    assert_error!(
        r#"
        extern crate alloc;

        use alloc::vec::Vec;

        fn main() {
            let mut values = Vec::new();
            values.push(1);
            let first = &values[0];
            values.push(2);
            println!("{}", first);
        }
        "#,
        @r#"
    Error: cannot borrow `values` as mutable because it is also borrowed as immutable
        ╭─[ main.rs:9:5 ]
        │
      9 │     values.push(2);
        │     ───┬──
        │        ╰──── mutable borrow occurs here
        │
        ├─[ main.rs:9:5 ]
        │
      8 │     let first = &values[0];
        │                  ───┬──
        │                     ╰──── immutable borrow occurs here
        │
     10 │     println!("{}", first);
        │     ───┬───
        │        ╰───── immutable borrow later used here
    ────╯
    "#
    );
}

#[test]
fn field_of_an_associated_type_keeps_what_it_borrows() {
    assert_error!(
        r#"
        extern crate alloc;

        use alloc::vec::Vec;

        struct Holder<I: Iterator> {
            item: Option<I::Item>,
            rest: I,
        }

        fn hold<I: Iterator>(mut rest: I) -> Holder<I> {
            let item = rest.next();
            Holder { item, rest }
        }

        fn main() {
            let mut values = Vec::new();
            values.push(1);
            let holder = hold(values.iter());
            let item = holder.item;
            values.push(3);
            println!("{} {}", item.unwrap(), holder.rest.count());
        }
        "#,
        @r#"
    Error: cannot borrow `values` as mutable because it is also borrowed as immutable
        ╭─[ main.rs:20:5 ]
        │
     20 │     values.push(3);
        │     ───┬──
        │        ╰──── mutable borrow occurs here
        │
        ├─[ main.rs:20:5 ]
        │
     18 │     let holder = hold(values.iter());
        │                       ───┬──
        │                          ╰──── immutable borrow occurs here
        │
     21 │     println!("{} {}", item.unwrap(), holder.rest.count());
        │                       ──┬─
        │                         ╰─── immutable borrow later used here
    ────╯
    "#
    );
}

#[test]
fn item_named_by_a_bound_returned_as_static() {
    assert_error!(
        r#"
        fn first<'a, I: Iterator<Item = &'a u32>>(mut items: I) -> &'static u32 {
            items.next().unwrap()
        }

        fn main() {
            let values = [1, 2];
            println!("{}", first(values.iter()));
        }
        "#,
        @"
    Error: lifetime may not live long enough
       ╭─[ main.rs:2:5 ]
       │
     2 │     items.next().unwrap()
       │     ──────────┬──────────
       │               ╰──────────── this requires that `'a` must outlive `'static`
    ───╯
    "
    );
}

#[test]
fn associated_types_that_carry_a_borrow() {
    assert_output(
        r#"
        extern crate alloc;

        use alloc::vec::Vec;

        struct Holder<I: Iterator> {
            item: Option<I::Item>,
            rest: I,
        }

        fn hold<I: Iterator>(mut rest: I) -> Holder<I> {
            let item = rest.next();
            Holder { item, rest }
        }

        fn first<'a, I: Iterator<Item = &'a u32>>(mut items: I) -> &'a u32 {
            items.next().unwrap()
        }

        fn total<'a, I: IntoIterator<Item = &'a u32>>(items: I) -> u32 {
            let mut total = 0;
            for item in items {
                total += *item;
            }
            total
        }

        fn main() {
            let mut values = Vec::new();
            values.push(1);
            values.push(2);
            let one = *values.iter().next().unwrap();
            let two = values[1];
            values.push(one + two);
            println!("{} {}", first(values.iter()), total(&values));
            let holder = hold(values.iter());
            let item = holder.item;
            println!("{} {}", item.unwrap(), holder.rest.count());
            values[0] = 4;
            println!("{}", values[0]);
        }
        "#,
        "
        1 6
        1 2
        4
        ",
    );
}

#[test]
fn declared_bound_of_a_callee_keeps_the_argument_borrowed() {
    assert_error!(
        r#"
        fn longer<'a, 'b>(x: &'a u32, y: &'b u32) -> &'b u32
        where
            'a: 'b,
        {
            if *y > 0 { x } else { y }
        }

        fn main() {
            let b = 1;
            let r;
            {
                let a = 2;
                r = longer(&a, &b);
            }
            println!("{r}");
        }
        "#,
        @r#"
    Error: `a` does not live long enough
        ╭─[ main.rs:13:20 ]
        │
     13 │         r = longer(&a, &b);
        │                    ─┬
        │                     ╰── borrowed value does not live long enough
     14 │     }
        │     ┬
        │     ╰── `a` dropped here while still borrowed
     15 │     println!("{r}");
        │     ───┬───
        │        ╰───── borrow later used here
    ────╯
    "#
    );
}

#[test]
fn argument_of_a_type_that_has_to_be_static() {
    assert_error!(
        r#"
        fn forever<T: 'static>(value: T) -> T {
            value
        }

        fn main() {
            let local = 1;
            let r = forever(&local);
            println!("{r}");
        }
        "#,
        @"
    Error: `local` does not live long enough
       ╭─[ main.rs:7:21 ]
       │
     7 │     let r = forever(&local);
       │                     ───┬──
       │                        ╰──── borrowed value does not live long enough
       │
     9 │ }
       │ ┬
       │ ╰── `local` dropped here while still borrowed
    ───╯
    "
    );
}

#[test]
fn implied_bound_of_a_callee_keeps_the_argument_borrowed() {
    assert_error!(
        r#"
        fn shorten<'a, 'b>(_witness: &'a &'b (), value: &'b u32) -> &'a u32 {
            value
        }

        fn main() {
            let unit = ();
            let witness = &unit;
            let r;
            {
                let local = 1;
                r = shorten(&witness, &local);
            }
            println!("{r}");
        }
        "#,
        @r#"
    Error: `local` does not live long enough
        ╭─[ main.rs:11:31 ]
        │
     11 │         r = shorten(&witness, &local);
        │                               ───┬──
        │                                  ╰──── borrowed value does not live long enough
     12 │     }
        │     ┬
        │     ╰── `local` dropped here while still borrowed
     13 │     println!("{r}");
        │     ───┬───
        │        ╰───── borrow later used here
    ────╯
    "#
    );
}

#[test]
fn calls_that_satisfy_lifetime_bounds() {
    assert_output(
        r#"
        extern crate alloc;

        use alloc::vec::Vec;

        fn longer<'a, 'b>(x: &'a u32, y: &'b u32) -> &'b u32
        where
            'a: 'b,
        {
            if *y > 0 { x } else { y }
        }

        fn forever<T: 'static>(value: T) -> T {
            value
        }

        trait Named {
            fn name(&self) -> &u32;
            fn rename(&mut self, name: u32);
        }

        struct One(u32);

        impl Named for One {
            fn name(&self) -> &u32 {
                &self.0
            }

            fn rename(&mut self, name: u32) {
                self.0 = name;
            }
        }

        fn same(x: &u32) -> &u32 {
            x
        }

        fn bump(x: &mut u32) {
            *x += 1;
        }

        fn add<'a>(values: &mut Vec<&'a u32>, value: &'a u32) {
            values.push(value);
        }

        struct Table {
            bump: fn(&mut u32),
            same: fn(&u32) -> &u32,
        }

        fn apply<F: Fn(&u32) -> &u32>(f: F, x: &u32) -> u32 {
            let local = 1;
            *f(&local) + *f(x)
        }

        fn call<'a>(f: fn(&'a u32) -> &'a u32, x: &'a u32) -> &'a u32 {
            f(x)
        }

        fn main() {
            let a = 2;
            let r;
            {
                let b = 1;
                r = *longer(&a, &b);
            }
            static FOREVER: u32 = 3;
            println!("{r} {}", forever(&FOREVER));

            let mut one = One(4);
            let named: &mut dyn Named = &mut one;
            let name = *named.name();
            named.rename(name + 1);
            println!("{}", named.name());

            let mut count = 0;
            let f: fn(&mut u32) = bump;
            f(&mut count);
            f(&mut count);
            let g = same;
            let first = *g(&count);
            count += 1;
            println!("{first} {}", g(&count));

            let table = Table { bump, same };
            (table.bump)(&mut count);
            let seen = (table.same)(&count);
            println!("{seen}");
            (table.bump)(&mut count);

            let mut values = Vec::new();
            let h = add;
            h(&mut values, &a);
            h(&mut values, &count);
            println!("{}", values.len());

            println!("{} {}", apply(same, &a), call(same, &a));
            let wrap: fn(u32) -> Option<u32> = Some;
            println!("{}", wrap(a).unwrap());
        }
        "#,
        "
        2 3
        5
        2 3
        4
        2
        3 2
        2
        ",
    );
}

#[test]
fn local_borrowed_for_an_argument_whose_impl_trait_is_bound_by_static() {
    assert_error!(
        r#"
        fn keep(_value: impl Copy + 'static) {}

        fn main() {
            let x = 1;
            keep(&x);
        }
        "#,
        @"
    Error: `x` does not live long enough
       ╭─[ main.rs:5:10 ]
       │
     5 │     keep(&x);
       │          ─┬
       │           ╰── borrowed value does not live long enough
     6 │ }
       │ ┬
       │ ╰── `x` dropped here while still borrowed
    ───╯
    "
    );
}

#[test]
fn impl_trait_bound_by_a_lifetime_of_the_signature() {
    assert_output(
        r#"
        fn second<'a>(_value: impl Copy + 'a, other: &'a u32) -> &'a u32 {
            other
        }

        fn main() {
            let x = 1;
            let y = 2;
            println!("{}", second(&x, &y));
        }
        "#,
        "2",
    );
}

#[test]
fn local_borrowed_for_a_type_whose_trait_is_bound_by_static() {
    assert_error!(
        r#"
        trait Forever: 'static {}

        struct Holder<'a>(&'a u32);

        impl Forever for Holder<'static> {}

        fn keep<T: Forever>(_value: T) {}

        fn main() {
            let x = 1;
            keep(Holder(&x));
        }
        "#,
        @"
    Error: `x` does not live long enough
        ╭─[ main.rs:11:17 ]
        │
     11 │     keep(Holder(&x));
        │                 ─┬
        │                  ╰── borrowed value does not live long enough
     12 │ }
        │ ┬
        │ ╰── `x` dropped here while still borrowed
    ────╯
    "
    );
}

#[test]
fn lifetime_bound_on_a_lifetime_parameter_of_a_where_clause() {
    assert_error!(
        r#"
        fn longer<'a, 'b>(x: &'a u32, _y: &'b u32) -> &'b u32
        where
            'b: 'a,
        {
            x
        }

        fn main() {
            println!("{}", longer(&1, &2));
        }
        "#,
        @"
    Error: lifetime may not live long enough
       ╭─[ main.rs:5:5 ]
       │
     5 │     x
       │     ┬
       │     ╰── this requires that `'a` must outlive `'b`
    ───╯
    "
    );
}

#[test]
fn methods_of_a_trait_with_a_lifetime_parameter_give_that_lifetime() {
    assert_output(
        r#"
        struct Wrapper<'a> {
            r: &'a u32,
        }

        trait Source<'a> {
            fn get(&self) -> &'a u32;

            fn twice(&self) -> (&'a u32, &'a u32) {
                (self.get(), self.get())
            }
        }

        impl<'a> Source<'a> for Wrapper<'a> {
            fn get(&self) -> &'a u32 {
                self.r
            }
        }

        fn through_bound<'a, T: Source<'a>>(source: &T) -> &'a u32 {
            source.get()
        }

        fn through_object<'a>(source: &dyn Source<'a>) -> &'a u32 {
            source.get()
        }

        fn through_default<'a>(wrapper: &Wrapper<'a>) -> &'a u32 {
            wrapper.twice().1
        }

        fn through_path<'a, T: Source<'a>>(source: &T) -> &'a u32 {
            <T as Source<'a>>::get(source)
        }

        fn main() {
            let x = 1;
            let wrapper = Wrapper { r: &x };
            println!("{}", through_bound(&wrapper));
            println!("{}", through_object(&wrapper));
            println!("{}", through_default(&wrapper));
            println!("{}", through_path(&wrapper));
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
fn method_of_a_trait_with_a_lifetime_parameter_called_through_a_bound() {
    assert_error!(
        r#"
        struct Wrapper<'a> {
            r: &'a u32,
        }

        trait Source<'a> {
            fn get(&self) -> &'a u32;
        }

        impl<'a> Source<'a> for Wrapper<'a> {
            fn get(&self) -> &'a u32 {
                self.r
            }
        }

        fn through_bound<'a, T: Source<'a>>(source: &T) -> &'static u32 {
            source.get()
        }

        fn main() {
            println!("{}", through_bound(&Wrapper { r: &1 }));
        }
        "#,
        @"
    Error: lifetime may not live long enough
        ╭─[ main.rs:16:5 ]
        │
     16 │     source.get()
        │     ──────┬─────
        │           ╰─────── this requires that `'a` must outlive `'static`
    ────╯
    "
    );
}

#[test]
fn method_of_a_trait_object_gives_the_lifetime_the_trait_object_says() {
    assert_error!(
        r#"
        struct Wrapper<'a> {
            r: &'a u32,
        }

        trait Source<'a> {
            fn get(&self) -> &'a u32;
        }

        impl<'a> Source<'a> for Wrapper<'a> {
            fn get(&self) -> &'a u32 {
                self.r
            }
        }

        fn through_object<'a>(source: &dyn Source<'a>) -> &'static u32 {
            source.get()
        }

        fn main() {
            println!("{}", through_object(&Wrapper { r: &1 }));
        }
        "#,
        @"
    Error: lifetime may not live long enough
        ╭─[ main.rs:16:5 ]
        │
     16 │     source.get()
        │     ──────┬─────
        │           ╰─────── this requires that `'a` must outlive `'static`
    ────╯
    "
    );
}

#[test]
fn default_method_of_a_trait_with_a_lifetime_parameter_keeps_the_borrow() {
    assert_error!(
        r#"
        struct Wrapper<'a> {
            r: &'a u32,
        }

        trait Source<'a> {
            fn get(&self) -> &'a u32;

            fn again(&self) -> &'a u32 {
                self.get()
            }
        }

        impl<'a> Source<'a> for Wrapper<'a> {
            fn get(&self) -> &'a u32 {
                self.r
            }
        }

        fn main() {
            let kept;
            {
                let x = 1;
                let wrapper = Wrapper { r: &x };
                kept = wrapper.again();
            }
            println!("{}", kept);
        }
        "#,
        @r#"
    Error: `x` does not live long enough
        ╭─[ main.rs:23:36 ]
        │
     23 │         let wrapper = Wrapper { r: &x };
        │                                    ─┬
        │                                     ╰── borrowed value does not live long enough
        │
     25 │     }
        │     ┬
        │     ╰── `x` dropped here while still borrowed
     26 │     println!("{}", kept);
        │     ───┬───
        │        ╰───── borrow later used here
    ────╯
    "#
    );
}

#[test]
fn impl_written_for_static_is_not_for_a_shorter_borrow() {
    assert_error!(
        r#"
        trait Keep {
            type Kept;

            fn keep(self) -> Self::Kept;
        }

        impl Keep for &'static u32 {
            type Kept = &'static u32;

            fn keep(self) -> &'static u32 {
                self
            }
        }

        fn keep_any<T: Keep>(value: T) -> T::Kept {
            value.keep()
        }

        fn main() {
            let kept;
            {
                let x = 1;
                kept = keep_any(&x);
            }
            println!("{}", kept);
        }
        "#,
        @r#"
    Error: `x` does not live long enough
        ╭─[ main.rs:23:25 ]
        │
     23 │         kept = keep_any(&x);
        │                         ─┬
        │                          ╰── borrowed value does not live long enough
     24 │     }
        │     ┬
        │     ╰── `x` dropped here while still borrowed
     25 │     println!("{}", kept);
        │     ───┬───
        │        ╰───── borrow later used here
    ────╯
    "#
    );
}

#[test]
fn impl_written_for_static_is_for_a_static_borrow() {
    assert_output(
        r#"
        trait Keep {
            type Kept;

            fn keep(self) -> Self::Kept;
        }

        impl Keep for &'static u32 {
            type Kept = &'static u32;

            fn keep(self) -> &'static u32 {
                self
            }
        }

        fn keep_any<T: Keep>(value: T) -> T::Kept {
            value.keep()
        }

        static SEVEN: u32 = 7;

        fn main() {
            let kept = keep_any(&SEVEN);
            println!("{}", kept);
        }
        "#,
        "7",
    );
}
