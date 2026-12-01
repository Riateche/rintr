//! `Box<T>`: the parts the compiler provides rather than `alloc` -- dereferencing a box,
//! dropping what it owns, and moving out of it -- and the `alloc` API built on them.
//!
//! As in `drop.rs`, a droppable value prints an identifying number when it is dropped, so the
//! expected output spells out the drop schedule.

use crate::{assert_error, runner::assert_output};

#[test]
fn deref_read_and_write() {
    assert_output(
        r#"
        extern crate alloc;

        use alloc::boxed::Box;

        fn main() {
            let mut b = Box::new(5u32);
            let x = *b;
            *b = 6;
            *b += 1;
            println!("{}", x);
            println!("{}", *b);
        }
        "#,
        "
        5
        7
        ",
    );
}

#[test]
fn deref_nested_box() {
    assert_output(
        r#"
        extern crate alloc;

        use alloc::boxed::Box;

        fn main() {
            let mut b = Box::new(Box::new(3u32));
            **b += 1;
            println!("{}", **b);
        }
        "#,
        "
        4
        ",
    );
}

#[test]
fn autoderef_method_and_field() {
    assert_output(
        r#"
        extern crate alloc;

        use alloc::boxed::Box;

        struct T {
            a: u32,
        }

        impl T {
            fn get(&self) -> u32 {
                self.a
            }

            fn inc(&mut self) {
                self.a += 1;
            }
        }

        fn main() {
            let mut b = Box::new(T { a: 2 });
            b.inc();
            println!("{}", b.get());
            b.a += 1;
            println!("{}", b.a);
        }
        "#,
        "
        3
        4
        ",
    );
}

/// `Box` is a tuple struct, but its fields are private to `alloc`: `b.1` has to reach the
/// tuple inside rather than the box's allocator.
#[test]
fn tuple_field_through_box() {
    assert_output(
        r#"
        extern crate alloc;

        use alloc::boxed::Box;

        fn main() {
            let b = Box::new((1u32, 2u32));
            println!("{}", b.1);
            println!("{}", b.0);
        }
        "#,
        "
        2
        1
        ",
    );
}

#[test]
fn deref_coercion_at_call() {
    assert_output(
        r#"
        extern crate alloc;

        use alloc::boxed::Box;

        fn show(x: &u32) {
            println!("{}", *x);
        }

        fn main() {
            let b = Box::new(5u32);
            show(&b);
        }
        "#,
        "
        5
        ",
    );
}

/// Calling `Deref::deref` runs `alloc`'s own `&**self`, which only terminates because `**self`
/// is a built-in dereference of the box.
#[test]
fn deref_trait_impls() {
    assert_output(
        r#"
        extern crate alloc;

        use alloc::boxed::Box;
        use core::ops::{Deref, DerefMut};

        fn get<D: Deref<Target = u32>>(d: D) -> u32 {
            *d
        }

        fn main() {
            let mut b = Box::new(5u32);
            *DerefMut::deref_mut(&mut b) += 1;
            println!("{}", *Deref::deref(&b));
            println!("{}", get(b));
        }
        "#,
        "
        6
        6
        ",
    );
}

#[test]
fn match_on_deref() {
    assert_output(
        r#"
        extern crate alloc;

        use alloc::boxed::Box;

        enum E {
            A(u32),
            B,
        }

        fn main() {
            let b = Box::new(E::A(9));
            match *b {
                E::A(x) => println!("{}", x),
                E::B => {}
            }
        }
        "#,
        "
        9
        ",
    );
}

#[test]
fn drop_contents() {
    assert_output(
        r#"
        extern crate alloc;

        use alloc::boxed::Box;

        struct S(u32);

        impl Drop for S {
            fn drop(&mut self) {
                println!("{}", self.0);
            }
        }

        fn main() {
            let b = Box::new(S(2));
            println!("{}", 1);
        }
        "#,
        "
        1
        2
        ",
    );
}

#[test]
fn drop_nested_boxes_and_recursive_list() {
    assert_output(
        r#"
        extern crate alloc;

        use alloc::boxed::Box;

        struct S(u32);

        impl Drop for S {
            fn drop(&mut self) {
                println!("{}", self.0);
            }
        }

        enum List {
            Cons(S, Box<List>),
            Nil,
        }

        fn main() {
            let nested = Box::new(Box::new(S(4)));
            let list = List::Cons(S(2), Box::new(List::Cons(S(3), Box::new(List::Nil))));
            println!("{}", 1);
            drop(list);
        }
        "#,
        "
        1
        2
        3
        4
        ",
    );
}

#[test]
fn drop_box_field() {
    assert_output(
        r#"
        extern crate alloc;

        use alloc::boxed::Box;

        struct S(u32);

        impl Drop for S {
            fn drop(&mut self) {
                println!("{}", self.0);
            }
        }

        struct Holder {
            first: Box<S>,
            second: Box<S>,
        }

        fn main() {
            let h = Holder {
                first: Box::new(S(1)),
                second: Box::new(S(2)),
            };
        }
        "#,
        "
        1
        2
        ",
    );
}

#[test]
fn drop_zero_sized_contents() {
    assert_output(
        r#"
        extern crate alloc;

        use alloc::boxed::Box;

        struct Z;

        impl Drop for Z {
            fn drop(&mut self) {
                println!("{}", 2);
            }
        }

        fn main() {
            let b = Box::new(Z);
            println!("{}", 1);
        }
        "#,
        "
        1
        2
        ",
    );
}

#[test]
fn drop_on_reassign() {
    assert_output(
        r#"
        extern crate alloc;

        use alloc::boxed::Box;

        struct S(u32);

        impl Drop for S {
            fn drop(&mut self) {
                println!("{}", self.0);
            }
        }

        fn main() {
            let mut b = Box::new(S(1));
            b = Box::new(S(3));
            println!("{}", 2);
        }
        "#,
        "
        1
        2
        3
        ",
    );
}

/// Unsized contents: nothing to drop in a `str`, and the slice's length comes from the
/// pointer the box holds.
#[test]
fn drop_unsized_contents() {
    assert_output(
        r#"
        extern crate alloc;

        use alloc::{boxed::Box, string::String, vec::Vec};

        fn main() {
            let s: Box<str> = String::new().into_boxed_str();
            let v: Vec<u32> = Vec::new();
            let b: Box<[u32]> = v.into_boxed_slice();
            println!("{}", s.len());
            println!("{}", b.len());
        }
        "#,
        "
        0
        0
        ",
    );
}

#[test]
fn move_out_drops_once() {
    assert_output(
        r#"
        extern crate alloc;

        use alloc::boxed::Box;

        struct S(u32);

        impl Drop for S {
            fn drop(&mut self) {
                println!("{}", self.0);
            }
        }

        fn main() {
            let b = Box::new(S(2));
            {
                let s = *b;
                println!("{}", 1);
            }
            println!("{}", 3);
        }
        "#,
        "
        1
        2
        3
        ",
    );
}

#[test]
fn into_inner() {
    assert_output(
        r#"
        #![feature(box_into_inner)]
        extern crate alloc;

        use alloc::boxed::Box;

        struct S(u32);

        impl Drop for S {
            fn drop(&mut self) {
                println!("{}", self.0);
            }
        }

        fn main() {
            let s = Box::into_inner(Box::new(S(2)));
            println!("{}", 1);
        }
        "#,
        "
        1
        2
        ",
    );
}

#[test]
fn reinitialize_after_move() {
    assert_output(
        r#"
        extern crate alloc;

        use alloc::boxed::Box;

        struct S(u32);

        impl Drop for S {
            fn drop(&mut self) {
                println!("{}", self.0);
            }
        }

        fn main() {
            let mut b = Box::new(S(1));
            let s = *b;
            drop(s);
            *b = S(3);
            println!("{}", 2);
        }
        "#,
        "
        1
        2
        3
        ",
    );
}

#[test]
fn partial_move_out_of_contents() {
    assert_output(
        r#"
        extern crate alloc;

        use alloc::boxed::Box;

        struct S(u32);

        impl Drop for S {
            fn drop(&mut self) {
                println!("{}", self.0);
            }
        }

        fn main() {
            let b = Box::new((S(1), S(3)));
            {
                let a = b.0;
                println!("{}", 2);
            }
        }
        "#,
        "
        2
        1
        3
        ",
    );
}

#[test]
fn use_after_move_out() {
    assert_error!(
        r#"
        extern crate alloc;

        use alloc::boxed::Box;

        struct S(u32);

        fn main() {
            let b = Box::new(S(1));
            let s = *b;
            let t = b;
        }
        "#,
        rustc: "use of moved value: `b`",
        @"
    Error: attempt to use binding `b` without initializing it
        ╭─[ main.rs:10:13 ]
        │
     10 │     let t = b;
        │             ┬
        │             ╰── uninitialized
    ────╯
    "
    );
}

#[test]
fn move_field_out_of_contents_implementing_drop() {
    assert_error!(
        r#"
        extern crate alloc;

        use alloc::boxed::Box;

        struct S(u32);

        struct P(S, S);

        impl Drop for P {
            fn drop(&mut self) {}
        }

        fn main() {
            let b = Box::new(P(S(1), S(2)));
            let s = b.0;
        }
        "#,
        rustc: "cannot move out of type `P`, which implements the `Drop` trait",
        @"
    Error: cannot partially move out of struct `crate::P` that implements `Drop`
        ╭─[ main.rs:15:13 ]
        │
     15 │     let s = b.0;
        │             ─┬─
        │              ╰─── partially uninitialized
    ────╯
    "
    );
}

#[test]
fn closure_moves_out_of_captured_box() {
    assert_output(
        r#"
        extern crate alloc;

        use alloc::boxed::Box;

        struct S(u32);

        impl Drop for S {
            fn drop(&mut self) {
                println!("{}", self.0);
            }
        }

        fn main() {
            let b = Box::new(S(2));
            let f = || {
                let s = *b;
                println!("{}", 1);
            };
            f();
            println!("{}", 3);
        }
        "#,
        "
        1
        2
        3
        ",
    );
}

#[test]
fn closure_copies_out_of_captured_box() {
    assert_output(
        r#"
        extern crate alloc;

        use alloc::boxed::Box;

        fn main() {
            let b = Box::new(5u32);
            let f = || *b;
            println!("{}", f());
            println!("{}", *b);
            let g = move || *b + 1;
            println!("{}", g());
        }
        "#,
        "
        5
        5
        6
        ",
    );
}

/// `Box`'s `Clone` writes the clone through `CloneToUninit`, which picks between two blanket
/// `CopySpec` impls by specialization.
#[test]
fn clone_is_independent() {
    assert_output(
        r#"
        extern crate alloc;

        use alloc::boxed::Box;

        fn main() {
            let b = Box::new(5u32);
            let mut c = b.clone();
            *c += 1;
            println!("{}", *b);
            println!("{}", *c);
        }
        "#,
        "
        5
        6
        ",
    );
}

#[test]
fn partial_eq() {
    assert_output(
        r#"
        extern crate alloc;

        use alloc::boxed::Box;

        fn main() {
            let b = Box::new(5u32);
            println!("{}", b == Box::new(5));
            println!("{}", b == Box::new(6));
        }
        "#,
        "
        true
        false
        ",
    );
}

#[test]
fn default() {
    assert_output(
        r#"
        extern crate alloc;

        use alloc::boxed::Box;

        fn main() {
            let b: Box<u32> = Default::default();
            println!("{}", *b);
        }
        "#,
        "
        0
        ",
    );
}

#[test]
fn as_ref_and_as_mut() {
    assert_output(
        r#"
        extern crate alloc;

        use alloc::boxed::Box;

        fn main() {
            let mut b = Box::new(5u32);
            *b.as_mut() += 1;
            let r: &u32 = b.as_ref();
            println!("{}", *r);
        }
        "#,
        "
        6
        ",
    );
}

#[test]
fn new_uninit() {
    assert_output(
        r#"
        extern crate alloc;

        use alloc::boxed::Box;

        fn main() {
            let mut b = Box::<u32>::new_uninit();
            b.write(4);
            let b = unsafe { b.assume_init() };
            println!("{}", *b);
        }
        "#,
        "
        4
        ",
    );
}

#[test]
fn into_raw_and_from_raw() {
    assert_output(
        r#"
        extern crate alloc;

        use alloc::boxed::Box;

        struct S(u32);

        impl Drop for S {
            fn drop(&mut self) {
                println!("{}", self.0);
            }
        }

        fn main() {
            let p = Box::into_raw(Box::new(S(2)));
            unsafe {
                (*p).0 += 1;
            }
            println!("{}", 1);
            let b = unsafe { Box::from_raw(p) };
        }
        "#,
        "
        1
        3
        ",
    );
}

#[test]
fn leak() {
    assert_output(
        r#"
        extern crate alloc;

        use alloc::boxed::Box;

        struct S(u32);

        impl Drop for S {
            fn drop(&mut self) {
                println!("{}", self.0);
            }
        }

        fn main() {
            let r: &mut S = Box::leak(Box::new(S(1)));
            r.0 += 1;
            println!("{}", r.0);
        }
        "#,
        "
        2
        ",
    );
}

#[test]
fn pin_drops_contents() {
    assert_output(
        r#"
        extern crate alloc;

        use alloc::boxed::Box;

        struct S(u32);

        impl Drop for S {
            fn drop(&mut self) {
                println!("{}", self.0);
            }
        }

        fn main() {
            let p = Box::pin(S(2));
            println!("{}", 1);
        }
        "#,
        "
        1
        2
        ",
    );
}

#[test]
fn manually_drop_keeps_contents() {
    assert_output(
        r#"
        extern crate alloc;

        use alloc::boxed::Box;
        use core::mem::ManuallyDrop;

        struct S(u32);

        impl Drop for S {
            fn drop(&mut self) {
                println!("{}", self.0);
            }
        }

        fn main() {
            let kept = ManuallyDrop::new(Box::new(S(1)));
            let released = ManuallyDrop::new(Box::new(S(3)));
            println!("{}", 2);
            drop(ManuallyDrop::into_inner(released));
        }
        "#,
        "
        2
        3
        ",
    );
}

/// Unsizing a box -- `Box<S>` to `Box<dyn Tr>`, or `Box<[T; N]>` to `Box<[T]>` -- is a
/// `CoerceUnsized` coercion of a struct, which is not supported: only references and raw
/// pointers unsize so far.
#[test]
#[ignore]
fn box_dyn_trait() {
    assert_output(
        r#"
        extern crate alloc;

        use alloc::boxed::Box;

        trait Tr {
            fn f(&self) -> u32;
        }

        struct S(u32);

        impl Tr for S {
            fn f(&self) -> u32 {
                self.0
            }
        }

        fn main() {
            let b: Box<dyn Tr> = Box::new(S(3));
            println!("{}", b.f());
        }
        "#,
        "
        3
        ",
    );
}

/// A call does not autoderef its callee yet, so `f()` fails for a `Box<F>` -- and for a `&F`
/// just as well -- with "expected function".
#[test]
#[ignore]
fn call_boxed_closure() {
    assert_output(
        r#"
        extern crate alloc;

        use alloc::boxed::Box;

        fn main() {
            let x = 7u32;
            let f = Box::new(move || x);
            println!("{}", f());
        }
        "#,
        "
        7
        ",
    );
}

/// Not specific to `Box`: `Option::as_deref` fails the same way for any `Deref` type, inside
/// the generic body of `Option::as_ref` (`expected &Option<&T>, provided &Option<T>`).
#[test]
#[ignore]
fn option_as_deref() {
    assert_output(
        r#"
        extern crate alloc;

        use alloc::boxed::Box;

        fn main() {
            let o: Option<Box<u32>> = Some(Box::new(2));
            let r: Option<&u32> = o.as_deref();
            println!("{}", *r.unwrap());
        }
        "#,
        "
        2
        ",
    );
}

/// Shrinking the vector's buffer calls `map_err(|_| ...)`, and a closure whose parameter is
/// `_` is not inferred against an `FnOnce(E)` bound yet -- `Ok(1).map_err(|_| 2)` fails the
/// same way. An empty vector never shrinks, which is why `drop_unsized_contents` works.
#[test]
#[ignore]
fn into_boxed_slice() {
    assert_output(
        r#"
        extern crate alloc;

        use alloc::{boxed::Box, vec::Vec};

        fn main() {
            let mut v = Vec::new();
            v.push(1u32);
            v.push(2u32);
            let b: Box<[u32]> = v.into_boxed_slice();
            println!("{}", b.len());
            println!("{}", b[1]);
        }
        "#,
        "
        2
        2
        ",
    );
}

/// `Pin`'s `Deref` goes through `Pin::as_ref`, whose body calls `Pin::new_unchecked` by its
/// bare name inside `impl<Ptr: Deref> Pin<Ptr>`; that `Pin` is taken as `Pin<Ptr>` rather
/// than a `Pin<_>` to infer.
#[test]
#[ignore]
fn pin_deref() {
    assert_output(
        r#"
        extern crate alloc;

        use alloc::boxed::Box;

        fn main() {
            let p = Box::pin(3u32);
            println!("{}", *p);
        }
        "#,
        "
        3
        ",
    );
}
