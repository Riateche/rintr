//! Assignment to place expressions, plain (`x = 1`) and compound (`x += 1`).
//!
//! Compound assignment reaches the same places plain assignment does, so each form below
//! is tested both ways. What differs is how it gets there: `x = 1` writes the place
//! directly, while `x += 1` hands it to `AddAssign::add_assign` as `&mut`, which is why
//! the forms that go through a deref are the interesting ones.

use crate::{assert_error, runner::assert_output};

#[test]
fn simple_assignment() {
    assert_output(
        r#"
        fn main() {
            let mut x = 1;
            println!("{}", x);
            x = 2;
            println!("{}", x);
            x = 3;
            println!("{}", x);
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
fn assign_struct_field() {
    assert_output(
        r#"
        struct S {
            a: u8,
            b: u32,
            c: u64,
        }
        fn main() {
            let mut s = S {
                a: 1_u8,
                b: 2_u32,
                c: 3_u64,
            };
            s.b = 20_u32;
            s.c = 30_u64;
            println!("{}", s.a);
            println!("{}", s.b);
            println!("{}", s.c);
        }
        "#,
        "
        1
        20
        30
        ",
    );
}

#[test]
fn assign_nested_struct_field() {
    assert_output(
        r#"
        struct Inner {
            n: u32,
            m: u64,
        }
        struct Outer {
            x: u8,
            inner: Inner,
        }
        fn main() {
            let mut o = Outer {
                x: 1_u8,
                inner: Inner { n: 2_u32, m: 3_u64 },
            };
            o.inner.m = 30_u64;
            println!("{}", o.x);
            println!("{}", o.inner.n);
            println!("{}", o.inner.m);
        }
        "#,
        "
        1
        2
        30
        ",
    );
}

#[test]
fn assign_tuple_struct_field() {
    assert_output(
        r#"
        struct S(u8, u32);
        fn main() {
            let mut s = S(1_u8, 2_u32);
            s.1 = 9_u32;
            println!("{}", s.0);
            println!("{}", s.1);
        }
        "#,
        "
        1
        9
        ",
    );
}

#[test]
fn assign_whole_struct() {
    assert_output(
        r#"
        struct S {
            a: u32,
            b: u64,
        }
        fn main() {
            let mut s = S { a: 1_u32, b: 2_u64 };
            s = S { a: 3_u32, b: 4_u64 };
            println!("{}", s.a);
            println!("{}", s.b);
        }
        "#,
        "
        3
        4
        ",
    );
}

#[test]
fn assign_field_through_mutable_reference() {
    assert_output(
        r#"
        struct S {
            a: u32,
            b: u64,
        }
        fn main() {
            let mut s = S { a: 1_u32, b: 2_u64 };
            {
                let r = &mut s;
                r.b = 20_u64;
            }
            println!("{}", s.a);
            println!("{}", s.b);
        }
        "#,
        "
        1
        20
        ",
    );
}

#[test]
fn assign_enum_value() {
    assert_output(
        r#"
        #[derive(Debug)]
        enum E {
            A(i32),
            B,
        }
        fn main() {
            let mut e = E::B;
            println!("{:?}", e);
            e = E::A(7);
            println!("{:?}", e);
        }
        "#,
        "
        B
        A(7)
        ",
    );
}

#[test]
fn compound_assignment_to_local() {
    assert_output(
        r#"
        fn main() {
            let mut x = 1;
            x += 2;
            println!("{}", x);
            x -= 1;
            println!("{}", x);
            x *= 10;
            println!("{}", x);
            x /= 4;
            println!("{}", x);
            x %= 4;
            println!("{}", x);
        }
        "#,
        "
        3
        2
        20
        5
        1
        ",
    );
}

#[test]
fn compound_assign_struct_field() {
    assert_output(
        r#"
        struct S {
            a: u8,
            b: u32,
            c: u64,
        }
        fn main() {
            let mut s = S {
                a: 1_u8,
                b: 2_u32,
                c: 3_u64,
            };
            s.b += 20_u32;
            s.c *= 10_u64;
            println!("{}", s.a);
            println!("{}", s.b);
            println!("{}", s.c);
        }
        "#,
        "
        1
        22
        30
        ",
    );
}

#[test]
fn compound_assign_nested_struct_field() {
    assert_output(
        r#"
        struct Inner {
            n: u32,
            m: u64,
        }
        struct Outer {
            x: u8,
            inner: Inner,
        }
        fn main() {
            let mut o = Outer {
                x: 1_u8,
                inner: Inner { n: 2_u32, m: 3_u64 },
            };
            o.inner.m += 30_u64;
            println!("{}", o.x);
            println!("{}", o.inner.n);
            println!("{}", o.inner.m);
        }
        "#,
        "
        1
        2
        33
        ",
    );
}

#[test]
fn compound_assign_tuple_struct_field() {
    assert_output(
        r#"
        struct S(u8, u32);
        fn main() {
            let mut s = S(1_u8, 2_u32);
            s.1 += 20_u32;
            println!("{}", s.0);
            println!("{}", s.1);
        }
        "#,
        "
        1
        22
        ",
    );
}

#[test]
fn compound_assign_through_mutable_reference() {
    assert_output(
        r#"
        fn main() {
            let mut x = 10_u32;
            {
                let r = &mut x;
                *r += 5_u32;
            }
            println!("{}", x);
        }
        "#,
        "15",
    );
}

#[test]
fn compound_assign_field_through_mutable_reference() {
    assert_output(
        r#"
        struct S {
            a: u32,
            b: u64,
        }
        fn main() {
            let mut s = S { a: 1_u32, b: 2_u64 };
            {
                let r = &mut s;
                r.b += 20_u64;
            }
            println!("{}", s.a);
            println!("{}", s.b);
        }
        "#,
        "
        1
        22
        ",
    );
}

/// `*b += 1` has to reach the pointee through `DerefMut`, not `Deref`: the place is being
/// written, so resolving it as a shared deref would either fail or write a copy.
#[test]
fn compound_assign_through_deref_mut() {
    assert_output(
        r#"
        use core::ops::{Deref, DerefMut};

        struct Holder {
            value: u32,
        }

        impl Deref for Holder {
            type Target = u32;
            fn deref(&self) -> &u32 {
                &self.value
            }
        }

        impl DerefMut for Holder {
            fn deref_mut(&mut self) -> &mut u32 {
                println!("{}", 100);
                &mut self.value
            }
        }

        fn main() {
            let mut h = Holder { value: 1_u32 };
            *h += 41_u32;
            println!("{}", h.value);
        }
        "#,
        "
        100
        42
        ",
    );
}

/// `x += 1` reads `x` before writing it, so an uninitialized place is caught the same way
/// reading one anywhere else is.
#[test]
fn compound_assign_to_uninitialized_local_is_rejected() {
    assert_error!(
        r#"
        fn main() {
            let mut x: u32;
            x += 1_u32;
            println!("{}", x);
        }
        "#,
        rustc: "used binding `x` isn't initialized",
        @"
    Error: attempt to use binding `x` without initializing it
       ╭─[ main.rs:3:5 ]
       │
     3 │     x += 1_u32;
       │     ┬
       │     ╰── uninitialized
    ───╯
    "
    );
}
