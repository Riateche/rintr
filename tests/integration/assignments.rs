//! Assignment to place expressions.
//!
//! Compound assignment (`x += 1`) is not covered: the operators are mapped to the
//! `AddAssign` family, but the receiver is passed by value rather than by `&mut`, so
//! every form currently fails to type-check.

use crate::runner::assert_output;

#[test]
fn simple_assignment() {
    assert_output(
        r#"
        fn main() {
            let mut x = 1_u32;
            println!("{}", x);
            x = 2_u32;
            println!("{}", x);
            x = 3_u32;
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
        struct S { a: u8, b: u32, c: u64 }
        fn main() {
            let mut s = S { a: 1_u8, b: 2_u32, c: 3_u64 };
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
        struct Inner { n: u32, m: u64 }
        struct Outer { x: u8, inner: Inner }
        fn main() {
            let mut o = Outer { x: 1_u8, inner: Inner { n: 2_u32, m: 3_u64 } };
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
        struct S { a: u32, b: u64 }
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
        struct S { a: u32, b: u64 }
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
        enum E { A(u32), B }
        fn main() {
            let mut e = E::B;
            println!("{}", e);
            e = E::A(7_u32);
            println!("{}", e);
        }
        "#,
        "
        B
        A(7)
        ",
    );
}
