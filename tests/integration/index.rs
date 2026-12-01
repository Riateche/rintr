//! Indexing through user `Index` / `IndexMut` implementations.
//!
//! `a[i]` is sugar for `*Index::index(&a, i)`, or `*IndexMut::index_mut(&mut a, i)` where
//! the result is written through. The tests here pin down which of the two a given position
//! selects, and that the result is a real place: assignable, referenceable, and usable as a
//! method receiver.

use crate::{assert_error, runner::assert_output};

#[test]
fn index_reads_through_custom_impl() {
    assert_output(
        r#"
        use core::ops::{Index, IndexMut};

        struct Pair {
            a: i64,
            b: i64,
        }

        impl Index<usize> for Pair {
            type Output = i64;
            fn index(&self, i: usize) -> &i64 {
                if i == 0 { &self.a } else { &self.b }
            }
        }

        impl IndexMut<usize> for Pair {
            fn index_mut(&mut self, i: usize) -> &mut i64 {
                if i == 0 { &mut self.a } else { &mut self.b }
            }
        }

        fn main() {
            let p = Pair { a: 5, b: 7 };
            println!("{}", p[0]);
            println!("{}", p[1]);
        }
        "#,
        "
        5
        7
        ",
    );
}

/// The index has no suffix, so its type comes from the one `Index` impl on `Pair`.
#[test]
fn index_infers_unsuffixed_literal() {
    assert_output(
        r#"
        use core::ops::{Index, IndexMut};

        struct Pair {
            a: i64,
            b: i64,
        }

        impl Index<usize> for Pair {
            type Output = i64;
            fn index(&self, i: usize) -> &i64 {
                if i == 0 { &self.a } else { &self.b }
            }
        }

        impl IndexMut<usize> for Pair {
            fn index_mut(&mut self, i: usize) -> &mut i64 {
                if i == 0 { &mut self.a } else { &mut self.b }
            }
        }

        fn main() {
            let p = Pair { a: 5, b: 7 };
            let i = 1;
            println!("{}", p[i]);
        }
        "#,
        "7",
    );
}

#[test]
fn index_assignment_writes_through_index_mut() {
    assert_output(
        r#"
        use core::ops::{Index, IndexMut};

        struct Pair {
            a: i64,
            b: i64,
        }

        impl Index<usize> for Pair {
            type Output = i64;
            fn index(&self, i: usize) -> &i64 {
                if i == 0 { &self.a } else { &self.b }
            }
        }

        impl IndexMut<usize> for Pair {
            fn index_mut(&mut self, i: usize) -> &mut i64 {
                if i == 0 { &mut self.a } else { &mut self.b }
            }
        }

        fn main() {
            let mut p = Pair { a: 5, b: 7 };
            p[0] = 9;
            p[1] = 11;
            println!("{}", p.a);
            println!("{}", p.b);
        }
        "#,
        "
        9
        11
        ",
    );
}

/// `+=` marks the place, so this has to reach `index_mut` rather than `index`.
#[test]
fn index_compound_assignment() {
    assert_output(
        r#"
        use core::ops::{Index, IndexMut};

        struct Pair {
            a: i64,
            b: i64,
        }

        impl Index<usize> for Pair {
            type Output = i64;
            fn index(&self, i: usize) -> &i64 {
                if i == 0 { &self.a } else { &self.b }
            }
        }

        impl IndexMut<usize> for Pair {
            fn index_mut(&mut self, i: usize) -> &mut i64 {
                if i == 0 { &mut self.a } else { &mut self.b }
            }
        }

        fn main() {
            let mut p = Pair { a: 5, b: 7 };
            p[0] += 37;
            println!("{}", p.a);
        }
        "#,
        "42",
    );
}

/// `&` keeps the shared impl; `&mut` is what selects `index_mut`.
#[test]
fn index_references() {
    assert_output(
        r#"
        use core::ops::{Index, IndexMut};

        struct Pair {
            a: i64,
            b: i64,
        }

        impl Index<usize> for Pair {
            type Output = i64;
            fn index(&self, i: usize) -> &i64 {
                if i == 0 { &self.a } else { &self.b }
            }
        }

        impl IndexMut<usize> for Pair {
            fn index_mut(&mut self, i: usize) -> &mut i64 {
                if i == 0 { &mut self.a } else { &mut self.b }
            }
        }

        fn main() {
            let mut p = Pair { a: 5, b: 7 };
            let shared = &p[1];
            println!("{}", *shared);
            let exclusive = &mut p[0];
            *exclusive = 3;
            println!("{}", p.a);
        }
        "#,
        "
        7
        3
        ",
    );
}

#[test]
fn index_as_call_argument() {
    assert_output(
        r#"
        use core::ops::{Index, IndexMut};

        struct Pair {
            a: i64,
            b: i64,
        }

        impl Index<usize> for Pair {
            type Output = i64;
            fn index(&self, i: usize) -> &i64 {
                if i == 0 { &self.a } else { &self.b }
            }
        }

        impl IndexMut<usize> for Pair {
            fn index_mut(&mut self, i: usize) -> &mut i64 {
                if i == 0 { &mut self.a } else { &mut self.b }
            }
        }

        fn double(x: i64) -> i64 {
            x + x
        }

        fn main() {
            let p = Pair { a: 5, b: 7 };
            println!("{}", double(p[1]));
        }
        "#,
        "14",
    );
}

/// The base is not indexable itself; the `Index` impl is found one `Deref` step further on,
/// and the write has to reach it through `DerefMut`.
#[test]
fn index_through_deref() {
    assert_output(
        r#"
        use core::ops::{Deref, DerefMut, Index, IndexMut};

        struct Pair {
            a: i64,
            b: i64,
        }

        impl Index<usize> for Pair {
            type Output = i64;
            fn index(&self, i: usize) -> &i64 {
                if i == 0 { &self.a } else { &self.b }
            }
        }

        impl IndexMut<usize> for Pair {
            fn index_mut(&mut self, i: usize) -> &mut i64 {
                if i == 0 { &mut self.a } else { &mut self.b }
            }
        }

        struct Holder {
            pair: Pair,
        }

        impl Deref for Holder {
            type Target = Pair;
            fn deref(&self) -> &Pair {
                &self.pair
            }
        }

        impl DerefMut for Holder {
            fn deref_mut(&mut self) -> &mut Pair {
                &mut self.pair
            }
        }

        fn main() {
            let mut h = Holder {
                pair: Pair { a: 5, b: 7 },
            };
            println!("{}", h[0]);
            h[0] = 9;
            println!("{}", h[0]);
            h[1] += 1;
            println!("{}", h[1]);
        }
        "#,
        "
        5
        9
        8
        ",
    );
}

/// A method on the indexed value. The `&mut self` one is the interesting half: the receiver
/// only learns it is a mutable place when the method call promotes, so the index has to
/// still be waiting at that point to pick `index_mut`.
#[test]
fn index_result_is_a_method_receiver() {
    assert_output(
        r#"
        use core::ops::{Index, IndexMut};

        struct Counter {
            n: i64,
        }

        impl Counter {
            fn get(&self) -> i64 {
                self.n
            }

            fn bump(&mut self) {
                self.n += 1;
            }
        }

        struct Holder {
            first: Counter,
            second: Counter,
        }

        impl Index<usize> for Holder {
            type Output = Counter;
            fn index(&self, i: usize) -> &Counter {
                if i == 0 { &self.first } else { &self.second }
            }
        }

        impl IndexMut<usize> for Holder {
            fn index_mut(&mut self, i: usize) -> &mut Counter {
                if i == 0 {
                    &mut self.first
                } else {
                    &mut self.second
                }
            }
        }

        fn main() {
            let mut h = Holder {
                first: Counter { n: 1 },
                second: Counter { n: 10 },
            };
            println!("{}", h[0].get());
            h[0].bump();
            h[0].bump();
            println!("{}", h[0].get());
            println!("{}", h[1].get());
        }
        "#,
        "
        1
        3
        10
        ",
    );
}

/// A non-integer index, which also proves the unsuffixed-literal heuristic does not misfire
/// when there is nothing numeric to choose.
#[test]
fn index_with_custom_key_type() {
    assert_output(
        r#"
        use core::ops::Index;

        struct Key {
            id: i64,
        }

        struct Table {
            a: i64,
            b: i64,
        }

        impl Index<Key> for Table {
            type Output = i64;
            fn index(&self, key: Key) -> &i64 {
                if key.id == 0 { &self.a } else { &self.b }
            }
        }

        fn main() {
            let t = Table { a: 5, b: 7 };
            println!("{}", t[Key { id: 1 }]);
        }
        "#,
        "7",
    );
}

/// Two `Index` impls on one type: the index expression's type selects between them.
#[test]
fn index_selects_impl_by_index_type() {
    assert_output(
        r#"
        use core::ops::Index;

        struct Key {
            id: i64,
        }

        struct Table {
            a: i64,
            b: i64,
        }

        impl Index<usize> for Table {
            type Output = i64;
            fn index(&self, i: usize) -> &i64 {
                if i == 0 { &self.a } else { &self.b }
            }
        }

        impl Index<Key> for Table {
            type Output = i64;
            fn index(&self, key: Key) -> &i64 {
                if key.id == 0 { &self.b } else { &self.a }
            }
        }

        fn main() {
            let t = Table { a: 5, b: 7 };
            println!("{}", t[0]);
            println!("{}", t[Key { id: 0 }]);
        }
        "#,
        "
        5
        7
        ",
    );
}

/// A generic self type: `Output` is the impl's own parameter, so it is only known once the
/// impl has been substituted.
///
/// The `IndexMut` half spells its return type out instead of writing `Self::Output`, because
/// an associated type declared on a *supertrait* does not resolve through a generic self
/// type. That gap is not specific to `Index` -- a plain `trait Extra<X>: Base<X>` hits it
/// too -- and the `DerefMut` tests spell their return types out for the same reason.
#[test]
fn index_on_generic_struct() {
    assert_output(
        r#"
        use core::ops::{Index, IndexMut};

        struct Wrapper<T> {
            value: T,
        }

        impl<T> Index<usize> for Wrapper<T> {
            type Output = T;
            fn index(&self, _i: usize) -> &Self::Output {
                &self.value
            }
        }

        impl<T> IndexMut<usize> for Wrapper<T> {
            fn index_mut(&mut self, _i: usize) -> &mut T {
                &mut self.value
            }
        }

        fn main() {
            let mut w: Wrapper<i64> = Wrapper { value: 5 };
            println!("{}", w[0]);
            w[0] = 9;
            println!("{}", w[0]);
        }
        "#,
        "
        5
        9
        ",
    );
}

/// An `Output` that is itself indexable, read and written through both levels.
#[test]
fn nested_index() {
    assert_output(
        r#"
        use core::ops::{Index, IndexMut};

        struct Row {
            a: i64,
            b: i64,
        }

        impl Index<usize> for Row {
            type Output = i64;
            fn index(&self, i: usize) -> &i64 {
                if i == 0 { &self.a } else { &self.b }
            }
        }

        impl IndexMut<usize> for Row {
            fn index_mut(&mut self, i: usize) -> &mut i64 {
                if i == 0 { &mut self.a } else { &mut self.b }
            }
        }

        struct Grid {
            first: Row,
            second: Row,
        }

        impl Index<usize> for Grid {
            type Output = Row;
            fn index(&self, i: usize) -> &Row {
                if i == 0 { &self.first } else { &self.second }
            }
        }

        impl IndexMut<usize> for Grid {
            fn index_mut(&mut self, i: usize) -> &mut Row {
                if i == 0 {
                    &mut self.first
                } else {
                    &mut self.second
                }
            }
        }

        fn main() {
            let mut g = Grid {
                first: Row { a: 1, b: 2 },
                second: Row { a: 3, b: 4 },
            };
            println!("{}", g[1][0]);
            g[1][0] = 9;
            println!("{}", g[1][0]);
            g[0][1] += 10;
            println!("{}", g[0][1]);
        }
        "#,
        "
        3
        9
        12
        ",
    );
}

/// An `Index<usize>` bound resolves the method with no impl in sight, and `Output` stays
/// associated until the body is instantiated.
#[test]
fn index_through_trait_bound() {
    assert_output(
        r#"
        use core::ops::{Index, IndexMut};

        struct Pair {
            a: i64,
            b: i64,
        }

        impl Index<usize> for Pair {
            type Output = i64;
            fn index(&self, i: usize) -> &i64 {
                if i == 0 { &self.a } else { &self.b }
            }
        }

        impl IndexMut<usize> for Pair {
            fn index_mut(&mut self, i: usize) -> &mut i64 {
                if i == 0 { &mut self.a } else { &mut self.b }
            }
        }

        fn first<T: Index<usize, Output = i64>>(x: &T) -> i64 {
            x[0]
        }

        fn set_first<T: IndexMut<usize, Output = i64>>(x: &mut T, value: i64) {
            x[0] = value;
        }

        fn main() {
            let mut p = Pair { a: 5, b: 7 };
            println!("{}", first(&p));
            set_first(&mut p, 9);
            println!("{}", p.a);
        }
        "#,
        "
        5
        9
        ",
    );
}

#[test]
fn index_without_index_impl() {
    assert_error!(
        r#"
        struct S {
            n: i64,
        }

        fn main() {
            let s = S { n: 1 };
            println!("{}", s[0]);
        }
        "#,
        rustc: "cannot index into a value of type `S`",
        @r#"
    Error: struct `crate::S` cannot be indexed
       ╭─[ main.rs:7:21 ]
       │
     7 │     println!("{}", s[0]);
       │                     ┬
       │                     ╰── `Index` is not implemented
    ───╯
    "#
    );
}

#[test]
fn assign_to_index_without_index_mut_impl() {
    assert_error!(
        r#"
        use core::ops::Index;

        struct Pair {
            a: i64,
            b: i64,
        }

        impl Index<usize> for Pair {
            type Output = i64;
            fn index(&self, i: usize) -> &i64 {
                if i == 0 { &self.a } else { &self.b }
            }
        }

        fn main() {
            let mut p = Pair { a: 5, b: 7 };
            p[0] = 9;
        }
        "#,
        rustc: "cannot assign to data in an index of `Pair`",
        @"
    Error: struct `crate::Pair` cannot be indexed as mutable
        ╭─[ main.rs:17:6 ]
        │
     17 │     p[0] = 9;
        │      ┬
        │      ╰── `IndexMut` is not implemented
    ────╯
    "
    );
}

#[test]
fn compound_assign_to_index_without_index_mut_impl() {
    assert_error!(
        r#"
        use core::ops::Index;

        struct Pair {
            a: i64,
            b: i64,
        }

        impl Index<usize> for Pair {
            type Output = i64;
            fn index(&self, i: usize) -> &i64 {
                if i == 0 { &self.a } else { &self.b }
            }
        }

        fn main() {
            let mut p = Pair { a: 5, b: 7 };
            p[0] += 1;
        }
        "#,
        rustc: "cannot assign to data in an index of `Pair`",
        @"
    Error: struct `crate::Pair` cannot be indexed as mutable
        ╭─[ main.rs:17:6 ]
        │
     17 │     p[0] += 1;
        │      ┬
        │      ╰── `IndexMut` is not implemented
    ────╯
    "
    );
}

#[test]
fn index_with_wrong_index_type() {
    assert_error!(
        r#"
        use core::ops::Index;

        struct Pair {
            a: i64,
            b: i64,
        }

        impl Index<usize> for Pair {
            type Output = i64;
            fn index(&self, i: usize) -> &i64 {
                if i == 0 { &self.a } else { &self.b }
            }
        }

        fn main() {
            let p = Pair { a: 5, b: 7 };
            println!("{}", p[true]);
        }
        "#,
        rustc: [
            "mismatched types",
            "expected `usize`, found `bool`",
        ],
        @r#"
    Error: struct `crate::Pair` cannot be indexed by `bool`
        ╭─[ main.rs:17:21 ]
        │
     17 │     println!("{}", p[true]);
        │                     ┬
        │                     ╰── `Index<bool>` is not implemented
    ────╯
    "#
    );
}

#[test]
fn mutable_index_through_deref_without_deref_mut() {
    assert_error!(
        r#"
        use core::ops::{Deref, Index, IndexMut};

        struct Pair {
            a: i64,
            b: i64,
        }

        impl Index<usize> for Pair {
            type Output = i64;
            fn index(&self, i: usize) -> &i64 {
                if i == 0 { &self.a } else { &self.b }
            }
        }

        impl IndexMut<usize> for Pair {
            fn index_mut(&mut self, i: usize) -> &mut i64 {
                if i == 0 { &mut self.a } else { &mut self.b }
            }
        }

        struct Holder {
            pair: Pair,
        }

        impl Deref for Holder {
            type Target = Pair;
            fn deref(&self) -> &Pair {
                &self.pair
            }
        }

        fn main() {
            let mut h = Holder {
                pair: Pair { a: 5, b: 7 },
            };
            h[0] = 9;
        }
        "#,
        rustc: "cannot borrow data in dereference of `Holder` as mutable",
        @"
    Error: struct `crate::Holder` cannot be dereferenced as mutable
        ╭─[ main.rs:36:5 ]
        │
     36 │     h[0] = 9;
        │     ┬
        │     ╰── `DerefMut` is not implemented
    ────╯
    "
    );
}

#[test]
fn index_output_equality_bound() {
    assert_output(
        r#"
        use core::ops::Index;

        struct Pair {
            a: i64,
            b: i64,
        }

        impl Index<usize> for Pair {
            type Output = i64;
            fn index(&self, i: usize) -> &i64 {
                if i == 0 { &self.a } else { &self.b }
            }
        }

        fn first<T: Index<usize, Output = i64>>(x: &T) -> i64 {
            x[0] + 1
        }

        fn main() {
            let p = Pair { a: 5, b: 7 };
            println!("{}", first(&p));
        }
        "#,
        "6",
    );
}

/// What an array can be indexed by is what a slice can be indexed by, and the error is
/// about the array.
#[test]
fn array_indexed_by_unsupported_type() {
    assert_error!(
        r#"
        fn main() {
            let a = [1u8, 2];
            let _x = a[true];
        }
        "#,
        rustc: "the type `[u8]` cannot be indexed by `bool`",
        @"
    Error: array `[u8; 2]` cannot be indexed by `bool`
       ╭─[ main.rs:3:15 ]
       │
     3 │     let _x = a[true];
       │               ┬
       │               ╰── `Index<bool>` is not implemented
    ───╯
    "
    );
}
