use crate::{assert_error, runner::assert_output};

#[test]
fn double_immutable_reference() {
    assert_output(
        r#"
        fn main() {
            let x = 1;
            let x_ref = &x;
            let x_ref2 = &x;
            println!("{}", x_ref);
            println!("{}", x_ref2);
        }
        "#,
        "
        1
        1",
    );
}

/// A reference is `Copy`, so a binding holding one is not moved out of by a use. `core`
/// says so with `impl<T: ?Sized> Copy for &T`, which is registered under an erased key --
/// finding it at all is what [`TypeKey::lookup_keys`] is for.
#[test]
fn reference_is_copy() {
    assert_output(
        r#"
        fn show(value: &i32) {
            println!("{}", *value);
        }

        fn main() {
            let x = 5;
            let r = &x;
            show(r);
            show(r);
            println!("{}", *r);
        }
        "#,
        "
        5
        5
        5
        ",
    );
}

/// A reference coerces to a raw pointer where one is expected -- in an argument, and in a
/// `let` with a type. `core` relies on it for `ptr::metadata(self)`.
#[test]
fn reference_coerces_to_pointer() {
    assert_output(
        r#"
        fn show(p: *const u32) {
            unsafe {
                println!("{}", *p);
            }
        }

        fn main() {
            let x = 5u32;
            show(&x);
            let q: *const u32 = &x;
            unsafe {
                println!("{}", *q);
            }
            let mut y = 7u32;
            let m: *mut u32 = &mut y;
            unsafe {
                *m = 9;
            }
            println!("{}", y);
        }
        "#,
        "
        5
        5
        9
        ",
    );
}

/// A generic `*const T` parameter infers `T` from the pointer it is given, wide or thin.
///
/// Wide only with `?Sized`: a plain `T` is `Sized`, and `[u32]` is not one of those.
#[test]
fn pointer_type_is_inferred() {
    assert_output(
        r#"
        fn id<T: ?Sized>(p: *const T) -> *const T {
            p
        }

        fn main() {
            let x = 5u32;
            let q = id(&x);
            unsafe {
                println!("{}", *q);
            }
            let a = [1u32, 2, 3];
            let s = id(&a as &[u32] as *const [u32]);
            unsafe {
                println!("{:?}", &*s);
            }
        }
        "#,
        "
        5
        [1, 2, 3]
        ",
    );
}

/// A shared reference is not a mutable pointer.
#[test]
fn shared_reference_does_not_coerce_to_mut_pointer() {
    assert_error!(
        r#"
        fn main() {
            let x = 5u32;
            let p: *mut u32 = &x;
            println!("{}", 1);
        }
        "#,
        rustc: [
            "mismatched types",
            "types differ in mutability",
        ],
        @"
    Error: type mismatch: expected `*mut u32`, provided `&u32`
       ╭─[ main.rs:3:23 ]
       │
     3 │     let p: *mut u32 = &x;
       │            ────┬───   ─┬
       │                │       ╰── type mismatch
       │                │
       │                ╰────────── expected due to this
    ───╯
    "
    );
}

#[test]
#[ignore]
fn double_mutable_reference() {
    assert_error!(
        r#"
        fn main() {
            let x = 1;
            let x_ref = &mut x;
            let x_ref2 = &mut x;
            println!("{}", x_ref);
            println!("{}", x_ref2);
        }
        "#,
        rustc: "cannot borrow `x` as mutable more than once at a time",
        @"
    Error: cannot borrow value as mutable more than once at a time
       ╭─[ main.rs:4:23 ]
       │
     4 │     let x_ref2 = &mut x;
       │                       ┬
       │                       ╰── second borrow occurs here
    ───╯
    "
    );
}

#[test]
#[ignore]
fn immutable_and_mutable_reference() {
    assert_error!(
        r#"
        fn main() {
            let x = 1;
            let x_ref = &x;
            let x_ref2 = &mut x;
            println!("{}", x_ref);
            println!("{}", x_ref2);
        }
        "#,
        rustc: "cannot borrow `x` as mutable because it is also borrowed as immutable",
        @"
    Error: cannot borrow value as mutable because it is also borrowed as immutable
       ╭─[ main.rs:4:23 ]
       │
     4 │     let x_ref2 = &mut x;
       │                       ┬
       │                       ╰── second borrow occurs here
    ───╯
    "
    );
}

#[test]
#[ignore]
fn mutable_and_immutable_reference() {
    assert_error!(
        r#"
        fn main() {
            let x = 1;
            let x_ref = &mut x;
            let x_ref2 = &x;
            println!("{}", x_ref);
            println!("{}", x_ref2);
        }
        "#,
        rustc: "cannot borrow `x` as immutable because it is also borrowed as mutable",
        @"
    Error: cannot borrow value as immutable because it is also borrowed as mutable
       ╭─[ main.rs:4:19 ]
       │
     4 │     let x_ref2 = &x;
       │                   ┬
       │                   ╰── second borrow occurs here
    ───╯
    "
    );
}

#[test]
fn double_mutable_reference_in_scopes() {
    assert_output(
        r#"
        fn main() {
            let mut x = 1;
            {
                let x_ref = &mut x;
                println!("{}", x_ref);
            }
            {
                let x_ref2 = &mut x;
                println!("{}", x_ref2);
            }
        }
        "#,
        "
        1
        1",
    );
}

#[test]
#[ignore]
fn assign_after_mut_ref() {
    assert_error!(
        r#"
        fn main() {
            let mut x = 1;
            let x_ref = &mut x;
            x = 2;
            x_ref;
        }
        "#,
        rustc: "cannot assign to `x` because it is borrowed",
        @"
    Error: cannot borrow value as mutable more than once at a time
       ╭─[ main.rs:4:5 ]
       │
     4 │     x = 2;
       │     ┬
       │     ╰── second borrow occurs here
    ───╯
    "
    );
}

#[test]
#[ignore]
fn assign_after_ref() {
    assert_error!(
        r#"
        fn main() {
            let mut x = 1;
            let x_ref = &x;
            x = 2;
            x_ref;
        }
        "#,
        rustc: "cannot assign to `x` because it is borrowed",
        @"
    Error: cannot borrow value as mutable because it is also borrowed as immutable
       ╭─[ main.rs:4:5 ]
       │
     4 │     x = 2;
       │     ┬
       │     ╰── second borrow occurs here
    ───╯
    "
    );
}

#[test]
fn double_mutable_reference_in_scopes_with_assign() {
    assert_output(
        r#"
        fn main() {
            let mut x = 1;
            {
                let x_ref = &mut x;
                println!("{}", &x_ref);
                *x_ref = 2;
            }
            {
                let x_ref2 = &mut x;
                println!("{}", x_ref2);
            }
        }
        "#,
        "
        1
        2
        ",
    );
}

#[test]
fn single_deref_assign() {
    assert_output(
        r#"
        fn main() {
            let mut x = 1;
            {
                let mut x_ref = &mut x;
                *x_ref = 2;
            }
            println!("{}", x);
        }
        "#,
        "2",
    );
}

#[test]
fn double_deref_assign() {
    assert_output(
        r#"
        fn main() {
            let mut x = 1;
            {
                let mut x_ref = &mut x;
                let x_ref_ref = &mut x_ref;
                **x_ref_ref = 2;
            }
            println!("{}", x);
        }
        "#,
        "2",
    );
}

#[test]
fn triple_deref_assign() {
    assert_output(
        r#"
        fn main() {
            let mut x = 1;
            {
                let mut x_ref = &mut x;
                let mut x_ref_ref = &mut x_ref;
                let mut x_ref_ref_ref = &mut x_ref_ref;
                ***x_ref_ref_ref = 2;
            }
            println!("{}", x);
        }
        "#,
        "2",
    );
}

/// Handing a `&mut` to a function reborrows it rather than moving it, so the binding it
/// came from is still usable afterwards.
#[test]
fn mutable_reference_is_reborrowed() {
    assert_output(
        r#"
        fn take(value: &mut i32) -> i32 {
            *value += 1;
            *value
        }

        fn twice(value: &mut i32) -> i32 {
            let first = take(value);
            let second = take(value);
            first + second
        }

        fn main() {
            let mut x = 1;
            println!("{}", twice(&mut x));
            println!("{}", x);
        }
        "#,
        "
        5
        3
        ",
    );
}

/// A method taking `&mut self` reborrows the receiver when it is already a `&mut`, so the
/// fields of the pointee can still be read afterwards.
#[test]
fn mutable_receiver_is_reborrowed() {
    assert_output(
        r#"
        struct Counter {
            value: i32,
        }

        impl Counter {
            fn bump(&mut self) -> i32 {
                self.value += 1;
                self.value
            }

            fn bump_and_report(&mut self) -> i32 {
                sum(self.bump(), self.value)
            }
        }

        fn sum(a: i32, b: i32) -> i32 {
            a + b
        }

        fn main() {
            let mut counter = Counter { value: 1 };
            println!("{}", counter.bump_and_report());
        }
        "#,
        "4",
    );
}

/// `*mut T` coerces to `*const T` wherever a coercion is allowed. `core::ptr::null` relies
/// on it: `without_provenance` returns `*const T` from a body that is a call returning
/// `*mut T`, and the coercion is also what tells that call what `T` is.
#[test]
fn mut_pointer_coerces_to_const_pointer() {
    assert_output(
        r#"
        fn weaken(p: *mut u32) -> *const u32 {
            p
        }

        fn show(p: *const u32) -> u32 {
            unsafe { *p }
        }

        fn main() {
            let mut x = 42u32;
            let m: *mut u32 = &mut x;
            let c: *const u32 = m;
            println!("{}", show(c));
            println!("{}", c as usize == m as usize);
            println!("{}", weaken(m) as usize == m as usize);
            println!("{}", show(m));

            let n = core::ptr::null::<u32>();
            println!("{}", n.is_null());
            println!("{}", n as usize);
            println!("{}", core::ptr::null_mut::<u32>().is_null());
            println!("{}", core::ptr::dangling::<u32>().is_null());
        }
        "#,
        "
        42
        true
        true
        42
        true
        0
        true
        false
        ",
    );
}

/// The tail expression of a block is a coercion site, like an argument or an ascribed
/// `let`, for a reference becoming a pointer as much as for a pointer losing `mut`.
#[test]
fn block_tail_coerces_to_pointer() {
    assert_output(
        r#"
        fn from_ref(r: &u32) -> *const u32 {
            r
        }

        fn from_mut_ref(r: &mut u32) -> *mut u32 {
            r
        }

        fn nested(p: *mut u32) -> *const u32 {
            { p }
        }

        // The tail is the last statement, not the last one without a semicolon: the `if`
        // here is a statement of its own, and the block's value is still `p`.
        fn after_statement(p: *mut u32) -> *const u32 {
            if true {}
            p
        }

        fn main() {
            let mut x = 5u32;
            unsafe {
                println!("{}", *from_ref(&x));
                println!("{}", *from_mut_ref(&mut x));
                println!("{}", *nested(&mut x));
                println!("{}", *after_statement(&mut x));
            }
        }
        "#,
        "
        5
        5
        5
        5
        ",
    );
}

/// The value an assignment stores is at a coercion site, and it is the place that decides
/// the type: a `*const T` place accepts a `*mut T`, and is also what tells the call that
/// produced the value what `T` is.
#[test]
fn assignment_coerces_to_pointer() {
    assert_output(
        r#"
        struct Cursor<T> {
            end: *const T,
        }

        fn main() {
            let mut x = 5u32;
            let mut p: *const u32 = &x;
            p = &mut x as *mut u32;
            unsafe {
                println!("{}", *p);
            }

            let mut c = Cursor {
                end: core::ptr::null::<u32>(),
            };
            c.end = &mut x as *mut u32;
            unsafe {
                println!("{}", *c.end);
            }
            // The pointee of the `*mut _` this produces is only known from the place.
            c.end = core::ptr::without_provenance_mut(8);
            println!("{}", c.end as usize);
        }
        "#,
        "
        5
        5
        8
        ",
    );
}

/// The two branches of an `if` meet at a coercion site, reached through the tail of the
/// branch that has to give way.
#[test]
fn if_branches_coerce_to_pointer() {
    assert_output(
        r#"
        fn pick(c: bool, p: *mut u32) -> *const u32 {
            if c { core::ptr::null::<u32>() } else { p }
        }

        fn main() {
            let mut x = 5u32;
            let m: *mut u32 = &mut x;
            println!("{}", pick(true, m).is_null());
            unsafe {
                println!("{}", *pick(false, m));
            }
        }
        "#,
        "
        true
        5
        ",
    );
}

/// A pointer never gains `mut` on its way out of a function.
#[test]
fn const_pointer_does_not_coerce_to_mut_pointer() {
    assert_error!(
        r#"
        fn strengthen(p: *const u32) -> *mut u32 {
            p
        }

        fn main() {
            let x = 5u32;
            println!("{}", strengthen(&x).is_null());
        }
        "#,
        rustc: [
            "mismatched types",
            "types differ in mutability",
        ],
        @"
    Error: type mismatch: expected `*mut u32`, provided `*const u32`
       ╭─[ main.rs:2:5 ]
       │
     2 │     p
       │     ┬
       │     ╰── type mismatch
       │
       ├─[ main.rs:2:5 ]
       │
     1 │ fn strengthen(p: *const u32) -> *mut u32 {
       │                                 ────┬───
       │                                     ╰───── expected `*mut u32` because of return type
    ───╯
    "
    );
}

/// The expression a `return` hands back is a coercion site, like the tail expression of a
/// block, an argument, or an ascribed `let`.
#[test]
fn return_coerces_to_pointer() {
    assert_output(
        r#"
        fn weaken(p: *mut u32) -> *const u32 {
            return p;
        }

        fn from_ref(r: &u32) -> *const u32 {
            return r;
        }

        fn early(p: *mut u32, flag: bool) -> *const u32 {
            if flag {
                return p;
            }
            p
        }

        fn main() {
            let mut x = 7u32;
            unsafe {
                println!("{}", *weaken(&mut x));
                println!("{}", *from_ref(&x));
                println!("{}", *early(&mut x, true));
                println!("{}", *early(&mut x, false));
            }
        }
        "#,
        "
        7
        7
        7
        7
        ",
    );
}

/// A `&mut T` is accepted where a `&T` is expected, at every coercion site, and stays
/// usable afterwards: what is passed on is a shared reborrow of the referent, not the
/// reference itself.
#[test]
fn mutable_reference_coerces_to_shared() {
    assert_output(
        r#"
        fn read(p: &u32) -> u32 {
            *p
        }
        fn shared(r: &mut u32) -> &u32 {
            r
        }
        fn generic<T: Copy>(p: &T) -> T {
            *p
        }
        fn main() {
            let mut x = 1u32;
            let r = &mut x;
            println!("{}", read(r));
            *r += 1;
            println!("{}", read(r));
            let s: &u32 = r;
            println!("{}", *s);
            println!("{}", *shared(r));
            println!("{}", generic(r));
            let mut y = 5u32;
            let mut a: &u32 = &0u32;
            a = &mut y;
            println!("{}", *a);
            println!("{}", read(&mut 7));
        }
        "#,
        "
        1
        2
        2
        2
        2
        5
        7
        ",
    );
}

/// Dropping `mut` combines with deref coercion: `&mut Vec<T>` reaches `&[T]`, `&mut String`
/// reaches `&str`, and `&mut &mut T` reaches `&T`.
#[test]
fn mutable_reference_coerces_to_shared_through_deref() {
    assert_output(
        r#"
        extern crate alloc;

        use alloc::{string::String, vec::Vec};
        fn slice(s: &[u8]) -> usize {
            s.len()
        }
        fn text(s: &str) -> usize {
            s.len()
        }
        fn read(p: &u32) -> u32 {
            *p
        }
        fn main() {
            let mut v = Vec::new();
            v.push(1u8);
            let m = &mut v;
            println!("{}", slice(m));
            m.push(2);
            println!("{}", slice(m));
            let mut s = String::new();
            println!("{}", text(&mut s));
            let mut array = [1u8, 2, 3];
            println!("{}", slice(&mut array));
            let mut x = 4u32;
            let mut y = &mut x;
            let nested = &mut y;
            println!("{}", read(nested));
        }
        "#,
        "
        1
        2
        0
        3
        4
        ",
    );
}

#[test]
fn raw_address_of_local() {
    assert_output(
        r#"
        fn main() {
            let mut x = 5u32;
            let p = &raw mut x;
            unsafe {
                *p += 1;
            }
            let q = &raw const x;
            println!("{}", unsafe { *q });
        }
        "#,
        "
        6
        ",
    );
}

#[test]
fn raw_address_of_field() {
    assert_output(
        r#"
        struct T {
            a: u32,
            b: u32,
        }

        fn main() {
            let mut t = T { a: 1, b: 3 };
            let p = &raw mut t.b;
            unsafe {
                *p = 4;
            }
            println!("{}", t.a);
            println!("{}", t.b);
        }
        "#,
        "
        1
        4
        ",
    );
}

/// A `&mut` coerces to a `&` inside a tuple, a variant constructor and a struct literal
/// whose expected type comes from the function's return type, the way `rustc` passes the
/// expectation down to the fields.
#[test]
fn mutable_reference_coerces_to_shared_inside_constructors() {
    assert_output(
        r#"
        struct Wrapper<T> {
            inner: T,
        }
        fn tuple(b: &mut [u8]) -> (&[u8], i16) {
            (b, 1)
        }
        fn variant(b: &mut [u8]) -> Option<&[u8]> {
            if b.is_empty() {
                return None;
            }
            Some(b)
        }
        fn variant_of_tuple(b: &mut [u8]) -> Option<(&[u8], i16)> {
            if b.is_empty() { None } else { Some((b, 2)) }
        }
        fn struct_(b: &mut [u8]) -> Wrapper<&[u8]> {
            Wrapper { inner: b }
        }
        fn main() {
            let mut a = [7u8, 8];
            let (t, n) = tuple(&mut a);
            println!("{} {}", t[0], n);
            println!("{}", variant(&mut a).unwrap()[1]);
            let (t, n) = variant_of_tuple(&mut a).unwrap();
            println!("{} {}", t[1], n);
            println!("{}", struct_(&mut a).inner.len());
        }
        "#,
        "
        7 1
        8
        8 2
        2
        ",
    );
}

/// A tuple of references matched against a tuple pattern, as `assert_eq!` expands to: the
/// literal's type comes from the other operand, not from the numeric fallback.
#[test]
fn tuple_of_references_in_match_scrutinee() {
    assert_output(
        r#"
        fn main() {
            let x: u32 = 1;
            let r = &x;
            match (r, &1) {
                (left, right) => println!("{}", *left == *right),
            }
        }
        "#,
        "
        true
        ",
    );
}

/// A zero-sized value has no bytes but it still has an address, and following a reference
/// to it must land on that address rather than on a stand-in.
#[test]
fn reborrow_of_zero_sized_value_keeps_address() {
    assert_output(
        r#"
        struct Empty;

        fn address<T>(r: &T) -> usize {
            r as *const T as usize
        }

        fn main() {
            let unit = ();
            let r = &unit;
            let again = &*r;
            println!("{}", address(again) == address(r));
            println!("{}", address(again) != 0);

            let empty = Empty;
            let r = &empty;
            let again = &*r;
            println!("{}", address(again) == address(r));
            let ref bound = *r;
            println!("{}", address(bound) == address(r));

            let units = [(); 3];
            let all = &units;
            println!("{}", address(&all[1]) == address(all));
        }
        "#,
        "
        true
        true
        true
        true
        true
        ",
    );
}

/// An empty slice still points into the array it was cut from.
#[test]
fn reborrow_of_empty_slice_keeps_address() {
    assert_output(
        r#"
        fn main() {
            let array = [1u8, 2, 3];
            let empty = &array[1..1];
            let again = &*empty;
            println!("{}", again.len());
            println!("{}", again.as_ptr() as usize == empty.as_ptr() as usize);
            println!("{}", again.as_ptr() as usize == array.as_ptr() as usize + 1);
        }
        "#,
        "
        0
        true
        true
        ",
    );
}

/// An empty `Vec` points at no allocation, and its slice reports that same dangling address.
#[test]
fn reborrow_of_empty_vec_slice_keeps_address() {
    assert_output(
        r#"
        extern crate alloc;

        use alloc::vec::Vec;

        fn main() {
            let v: Vec<u32> = Vec::new();
            let slice: &[u32] = &v;
            let again = &*slice;
            println!("{}", again.len());
            println!("{}", again.as_ptr() as usize == v.as_ptr() as usize);
            println!("{}", again.as_ptr().is_null());
        }
        "#,
        "
        0
        true
        false
        ",
    );
}
