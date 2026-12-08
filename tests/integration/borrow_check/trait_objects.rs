//! Trait objects: what they keep borrowed, and for how long they are said to live.

use crate::{assert_error, runner::assert_output};

#[test]
fn result_of_a_trait_object_method_keeps_the_receiver_borrowed() {
    assert_error!(
        r#"
        trait Named {
            fn name(&self) -> &u32;
        }

        struct One(u32);

        impl Named for One {
            fn name(&self) -> &u32 {
                &self.0
            }
        }

        fn main() {
            let mut one = One(1);
            let named: &dyn Named = &one;
            let name = named.name();
            one.0 = 2;
            println!("{name}");
        }
        "#,
        @r#"
    Error: cannot assign to `one.0` because it is borrowed
        ╭─[ main.rs:17:5 ]
        │
     17 │     one.0 = 2;
        │     ────┬────
        │         ╰────── `one.0` is assigned to here but it was already borrowed
        │
        ├─[ main.rs:17:5 ]
        │
     15 │     let named: &dyn Named = &one;
        │                             ──┬─
        │                               ╰─── `one` is borrowed here
        │
     18 │     println!("{name}");
        │     ───┬───
        │        ╰───── borrow later used here
    ────╯
    "#
    );
}

#[test]
fn trait_object_behind_a_reference_keeps_what_the_value_borrows() {
    assert_error!(
        r#"
        trait Named {
            fn name(&self) -> u32;
        }

        struct Holder<'a>(&'a u32);

        impl Named for Holder<'_> {
            fn name(&self) -> u32 {
                *self.0
            }
        }

        fn main() {
            let mut value = 1;
            let holder = Holder(&value);
            let named: &dyn Named = &holder;
            value = 2;
            println!("{} {value}", named.name());
        }
        "#,
        @r#"
    Error: cannot assign to `value` because it is borrowed
        ╭─[ main.rs:17:5 ]
        │
     17 │     value = 2;
        │     ────┬────
        │         ╰────── `value` is assigned to here but it was already borrowed
        │
        ├─[ main.rs:17:5 ]
        │
     15 │     let holder = Holder(&value);
        │                         ───┬──
        │                            ╰──── `value` is borrowed here
        │
     18 │     println!("{} {value}", named.name());
        │                            ──┬──
        │                              ╰──── borrow later used here
    ────╯
    "#
    );
}

#[test]
fn trait_object_that_is_said_to_be_static() {
    assert_error!(
        r#"
        trait Named {
            fn name(&self) -> u32;
        }

        struct Holder<'a>(&'a u32);

        impl Named for Holder<'_> {
            fn name(&self) -> u32 {
                *self.0
            }
        }

        fn forever<'a, 'b>(holder: &'a Holder<'b>) -> &'a (dyn Named + 'static) {
            holder
        }

        fn main() {
            let value = 1;
            println!("{}", forever(&Holder(&value)).name());
        }
        "#,
        @"
    Error: lifetime may not live long enough
        ╭─[ main.rs:14:5 ]
        │
     14 │     holder
        │     ───┬──
        │        ╰──── this requires that `'b` must outlive `'static`
    ────╯
    "
    );
}

#[test]
fn trait_object_returned_for_longer_than_it_is_said_to_live() {
    assert_error!(
        r#"
        trait Named {
            fn name(&self) -> &u32;
        }

        struct Holder<'a>(&'a u32);

        impl Named for Holder<'_> {
            fn name(&self) -> &u32 {
                self.0
            }
        }

        fn name<'a, 'b>(named: &'a (dyn Named + 'b)) -> &'b u32 {
            named.name()
        }

        fn main() {
            let value = 1;
            println!("{}", name(&Holder(&value)));
        }
        "#,
        @"
    Error: lifetime may not live long enough
        ╭─[ main.rs:14:5 ]
        │
     14 │     named.name()
        │     ──────┬─────
        │           ╰─────── this requires that `'a` must outlive `'b`
    ────╯
    "
    );
}

#[test]
fn trait_object_keeps_what_a_method_is_given_for_its_argument() {
    assert_error!(
        r#"
        extern crate alloc;

        use alloc::vec::Vec;

        trait Sink<T> {
            fn put(&mut self, item: T);
        }

        impl<'a> Sink<&'a u32> for Vec<&'a u32> {
            fn put(&mut self, item: &'a u32) {
                self.push(item);
            }
        }

        fn main() {
            let mut seen: Vec<&u32> = Vec::new();
            {
                let sink: &mut dyn Sink<&u32> = &mut seen;
                let local = 1;
                sink.put(&local);
            }
            println!("{}", seen.len());
        }
        "#,
        @r#"
    Error: `local` does not live long enough
        ╭─[ main.rs:20:18 ]
        │
     20 │         sink.put(&local);
        │                  ───┬──
        │                     ╰──── borrowed value does not live long enough
     21 │     }
        │     ┬
        │     ╰── `local` dropped here while still borrowed
     22 │     println!("{}", seen.len());
        │                    ──┬─
        │                      ╰─── borrow later used here
    ────╯
    "#
    );
}

#[test]
fn trait_objects_that_live_long_enough() {
    assert_output(
        r#"
        extern crate alloc;

        use alloc::vec::Vec;

        trait Named {
            fn name(&self) -> &u32;
        }

        struct Holder<'a>(&'a u32);

        impl Named for Holder<'_> {
            fn name(&self) -> &u32 {
                self.0
            }
        }

        trait Sink<T> {
            fn put(&mut self, item: T);
        }

        impl<'a> Sink<&'a u32> for Vec<&'a u32> {
            fn put(&mut self, item: &'a u32) {
                self.push(item);
            }
        }

        struct Shown<'a> {
            named: &'a dyn Named,
        }

        fn show(named: &dyn Named) -> u32 {
            *named.name()
        }

        fn name<'a, 'b>(named: &'a (dyn Named + 'b)) -> &'a u32 {
            named.name()
        }

        fn feed<'a>(sink: &mut dyn Sink<&'a u32>, item: &'a u32) {
            sink.put(item);
        }

        fn main() {
            let mut value = 1;
            {
                let holder = Holder(&value);
                let named: &dyn Named = &holder;
                let shown = Shown { named };
                println!("{} {} {}", show(&holder), name(named), shown.named.name());
            }
            value += 1;

            let mut seen: Vec<&u32> = Vec::new();
            {
                let sink: &mut dyn Sink<&u32> = &mut seen;
                sink.put(&value);
                feed(sink, &value);
            }
            println!("{}", seen.len());
        }
        "#,
        "
        1 1 1
        2
        ",
    );
}

#[test]
fn method_of_a_trait_with_a_lifetime_parameter_called_on_a_trait_object() {
    assert_output(
        r#"
        trait Source<'a> {
            fn get(&self) -> &'a u32;
        }

        struct Wrapper<'a>(&'a u32);

        impl<'a> Source<'a> for Wrapper<'a> {
            fn get(&self) -> &'a u32 {
                self.0
            }
        }

        fn main() {
            let value = 1;
            let wrapper = Wrapper(&value);
            let source: &dyn Source = &wrapper;
            println!("{}", source.get());
        }
        "#,
        "1",
    );
}
