//! Tuple values and tuple types: construction, field access, destructuring, printing,
//! and writing a tuple in type position -- `let t: (u32, u64)`, a parameter, a return
//! type, a struct field, a generic argument.

use crate::{assert_error, runner::assert_output};

#[test]
fn tuples() {
    assert_output(
        r#"
        fn main() {
            let a = (2, true);
            println!("{}", a.0);
            println!("{}", a.1);
        }
        "#,
        "
        2
        true
        ",
    );
}

#[test]
fn unit_value() {
    assert_output(
        r#"
        fn main() {
            let u = ();
            println!("{:?}", u);
            let annotated: () = ();
            println!("{:?}", annotated);
        }
        "#,
        "
        ()
        ()
        ",
    );
}

#[test]
fn single_element_tuple() {
    assert_output(
        r#"
        fn main() {
            let t = (1,);
            println!("{:?}", t.0);
            println!("{:?}", t);
        }
        "#,
        "
        1
        (1,)
        ",
    );
}

// Printing the whole tuple walks the fields by byte offset, unlike `t.0` / `t.1` which
// resolve each offset independently.
#[test]
fn print_whole_tuple() {
    assert_output(
        r#"
        fn main() {
            let t = (1_u8, 2_u32, 3_u64);
            println!("{:?}", t);
        }
        "#,
        "(1, 2, 3)",
    );
}

#[test]
fn tuple_field_access_at_nonzero_offset() {
    assert_output(
        r#"
        fn main() {
            let t = (1_u8, 2_u32, 3_u64);
            println!("{}", t.0);
            println!("{}", t.1);
            println!("{}", t.2);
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
fn nested_tuple() {
    assert_output(
        r#"
        fn main() {
            let t = (1_u32, (2_u32, 3_u64));
            println!("{:?}", t.0);
            println!("{:?}", t.1.0);
            println!("{:?}", t.1.1);
            println!("{:?}", t);
        }
        "#,
        "
        1
        2
        3
        (1, (2, 3))
        ",
    );
}

#[test]
fn tuple_destructuring() {
    assert_output(
        r#"
        fn main() {
            let (a, b, c) = (1_u8, 2_u32, 3_u64);
            println!("{}", a);
            println!("{}", b);
            println!("{}", c);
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
fn nested_tuple_destructuring() {
    assert_output(
        r#"
        fn main() {
            let ((a, b), c) = ((1_u32, 2_u64), 3_u8);
            println!("{}", a);
            println!("{}", b);
            println!("{}", c);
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
fn tuple_field_assignment() {
    assert_output(
        r#"
        fn main() {
            let mut t = (1_u8, 2_u32);
            t.1 = 9_u32;
            println!("{:?}", t.0);
            println!("{:?}", t.1);
            println!("{:?}", t);
        }
        "#,
        "
        1
        9
        (1, 9)
        ",
    );
}

#[test]
fn tuple_inside_struct() {
    assert_output(
        r#"
        struct S {
            n: u8,
        }
        fn main() {
            let t = (S { n: 1_u8 }, 2_u32);
            println!("{}", t.0.n);
            println!("{}", t.1);
        }
        "#,
        "
        1
        2
        ",
    );
}

#[test]
fn tuple_has_no_such_field() {
    assert_error!(
        r#"
        fn main() {
            let t = (1_u32, 2_u64);
            println!("{}", t.5);
        }
        "#,
        rustc: "no field `5` on type `(u32, u64)`",
        @r#"
    Error: no field `5` on tuple `(u32, u64)`
       ╭─[ main.rs:3:20 ]
       │
     3 │     println!("{}", t.5);
       │                    ┬
       │                    ╰── unknown field
    ───╯
    "#
    );
}

#[test]
fn tuple_cannot_be_dereferenced() {
    assert_error!(
        r#"
        fn main() {
            let t = (1_u32, 2_u64);
            let _x = *t;
        }
        "#,
        rustc: "type `(u32, u64)` cannot be dereferenced",
        @"
    Error: tuple `(u32, u64)` cannot be dereferenced
       ╭─[ main.rs:3:14 ]
       │
     3 │     let _x = *t;
       │              ─┬
       │               ╰── not a reference
    ───╯
    "
    );
}

// A tuple type annotation is what gives the literals their widths: without it the two
// fields would both fall back to `i32`.
#[test]
fn tuple_type_annotation() {
    assert_output(
        r#"
        fn main() {
            let t: (u8, u64) = (1, 2);
            println!("{:?}", t.0);
            println!("{:?}", t.1);
            println!("{:?}", t);
        }
        "#,
        "
        1
        2
        (1, 2)
        ",
    );
}

#[test]
fn tuple_type_in_function_signature() {
    assert_output(
        r#"
        fn swap(t: (u32, u64)) -> (u64, u32) {
            (t.1, t.0)
        }
        fn main() {
            println!("{:?}", swap((1, 2)));
        }
        "#,
        "(2, 1)",
    );
}

// `(T,)` is a one-element tuple; `(T)` is just `T` in parentheses.
#[test]
fn single_element_tuple_type_versus_parenthesized_type() {
    assert_output(
        r#"
        fn main() {
            let single: (u32,) = (7,);
            println!("{:?}", single);
            let parenthesized: (u32) = 7;
            println!("{:?}", parenthesized);
        }
        "#,
        "
        (7,)
        7
        ",
    );
}

#[test]
fn nested_tuple_type() {
    assert_output(
        r#"
        fn main() {
            let t: ((u8, u8), u32) = ((1, 2), 3);
            println!("{:?}", t.0.1);
            println!("{:?}", t);
        }
        "#,
        "
        2
        ((1, 2), 3)
        ",
    );
}

#[test]
fn unit_inside_tuple_type() {
    assert_output(
        r#"
        fn main() {
            let t: ((), u8) = ((), 4);
            println!("{:?}", t);
        }
        "#,
        "((), 4)",
    );
}

#[test]
fn tuple_type_as_struct_field() {
    assert_output(
        r#"
        struct Wrapper {
            pair: (u8, u32),
        }
        fn main() {
            let w = Wrapper { pair: (9, 10) };
            println!("{:?}", w.pair);
            println!("{:?}", w.pair.1);
        }
        "#,
        "
        (9, 10)
        10
        ",
    );
}

#[test]
fn reference_to_tuple_type() {
    assert_output(
        r#"
        fn main() {
            let t = (6_u8, 7_u32);
            let r: &(u8, u32) = &t;
            println!("{:?}", *r);
            println!("{:?}", r.1);
        }
        "#,
        "
        (6, 7)
        7
        ",
    );
}

#[test]
fn tuple_type_as_generic_argument() {
    assert_output(
        r#"
        fn main() {
            let o: Option<(u8, u32)> = Some((1, 2));
            match o {
                Some(p) => println!("{:?}", p),
                None => println!("{:?}", 0),
            }
        }
        "#,
        "(1, 2)",
    );
}

// The generic parameter is only mentioned inside the tuple, so it has to be inferred
// through the tuple's fields.
#[test]
fn generic_parameter_inferred_through_tuple_type() {
    assert_output(
        r#"
        fn first<T>(t: ((T, u8), u32)) -> T {
            t.0.0
        }
        fn pair<T>(a: T, b: T) -> (T, T) {
            (a, b)
        }
        fn main() {
            println!("{:?}", first(((9_u64, 1), 2)));
            println!("{:?}", pair(1_u8, 2_u8));
        }
        "#,
        "
        9
        (1, 2)
        ",
    );
}

#[test]
fn trait_impl_for_tuple_type() {
    assert_output(
        r#"
        trait Sum {
            fn sum(self) -> u32;
        }
        impl Sum for (u32, u32) {
            fn sum(self) -> u32 {
                self.0 + self.1
            }
        }
        fn main() {
            let t: (u32, u32) = (1, 2);
            println!("{}", t.sum());
        }
        "#,
        "3",
    );
}

// Matching the qualified path against the impl means inferring `T` by walking the two
// tuples in the trait argument side by side.
#[test]
fn qualified_trait_path_with_tuple_generic_argument() {
    assert_output(
        r#"
        trait Extract<T> {
            fn extract(value: T) -> u32;
        }
        struct S;
        impl<T> Extract<(T, u8)> for S {
            fn extract(value: (T, u8)) -> u32 {
                value.1 as u32
            }
        }
        fn main() {
            println!("{}", <S as Extract<(u64, u8)>>::extract((7, 3)));
        }
        "#,
        "3",
    );
}

#[test]
fn tuple_type_field_count_mismatch() {
    assert_error!(
        r#"
        fn main() {
            let t: (u32, u64) = (1, 2, 3);
            println!("{}", t.0);
        }
        "#,
        rustc: [
            "mismatched types",
            "expected a tuple with 2 elements, found one with 3 elements",
        ],
        @"
    Error: type mismatch: expected `(u32, u64)`, provided `({integer}, {integer}, {integer})`
       ╭─[ main.rs:2:25 ]
       │
     2 │     let t: (u32, u64) = (1, 2, 3);
       │            ─────┬────   ────┬────
       │                 │           ╰────── type mismatch
       │                 │
       │                 ╰────────────────── expected due to this
    ───╯
    "
    );
}

#[test]
fn tuple_type_field_type_mismatch() {
    assert_error!(
        r#"
        fn main() {
            let t: (u32, bool) = (1, 2);
            println!("{}", t.0);
        }
        "#,
        rustc: [
            "mismatched types",
            "expected `bool`, found integer",
        ],
        @"
    Error: type mismatch: expected `bool`, provided `{integer}`
       ╭─[ main.rs:2:30 ]
       │
     2 │     let t: (u32, bool) = (1, 2);
       │                              ┬
       │                              ╰── type mismatch
    ───╯
    "
    );
}
