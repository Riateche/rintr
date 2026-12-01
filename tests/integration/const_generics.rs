//! Tests for const generic parameters (`struct S<const N: usize>`).
//!
//! Const parameters are carried alongside type parameters as `Parameter::Const` and
//! instantiated to a `ConstParameterValue` — an integer of a definite width, a `bool`, or
//! a `char`. These tests pin down which value kinds round-trip from the argument list to
//! a value read inside a body, how a const argument is matched positionally against the
//! declaration, how a missing argument is inferred or defaulted, and which argument forms
//! the evaluator rejects.

use crate::{assert_error, runner::assert_output};

#[test]
fn struct_const_generics() {
    assert_output(
        r#"
        struct S<const C: usize>(u32);

        impl<const C: usize> S<C> {
            fn report(&self) {
                println!("{}", C);
                println!("{}", self.0);
            }
        }

        fn main() {
            let s = S::<2>(3);
            s.report();
        }
        "#,
        "
        2
        3
        ",
    );
}

#[test]
fn const_param_integer_types() {
    assert_output(
        r#"
        fn show_u8<const N: u8>() {
            println!("{}", N);
        }

        fn show_i32<const N: i32>() {
            println!("{}", N);
        }

        fn show_u64<const N: u64>() {
            println!("{}", N);
        }

        fn show_isize<const N: isize>() {
            println!("{}", N);
        }

        fn show_usize<const N: usize>() {
            println!("{}", N);
        }

        fn main() {
            show_u8::<255>();
            show_i32::<100>();
            show_u64::<9000>();
            show_isize::<11>();
            show_usize::<7>();
        }
        "#,
        "
        255
        100
        9000
        11
        7
        ",
    );
}

// `syn` folds a leading `-` into the literal token itself, so a negative const argument
// reaches the evaluator as a single `Lit::Int` rather than as a unary expression.
#[test]
fn negative_const_arg() {
    assert_output(
        r#"
        fn show<const N: i32>() {
            println!("{}", N);
        }

        fn main() {
            show::<-5>();
        }
        "#,
        "-5",
    );
}

#[test]
fn bool_const_param() {
    assert_output(
        r#"
        fn show<const B: bool>() {
            println!("{}", B);
        }

        fn main() {
            show::<true>();
            show::<false>();
        }
        "#,
        "
        true
        false
        ",
    );
}

#[test]
fn char_const_param() {
    assert_output(
        r#"
        fn show<const C: char>() {
            println!("{}", C);
        }

        fn main() {
            show::<'x'>();
        }
        "#,
        "x",
    );
}

#[test]
fn byte_literal_const_arg() {
    assert_output(
        r#"
        fn show<const N: u8>() {
            println!("{}", N);
        }

        fn main() {
            show::<b'A'>();
        }
        "#,
        "65",
    );
}

#[test]
fn const_arg_with_matching_suffix() {
    assert_output(
        r#"
        fn show<const N: usize>() {
            println!("{}", N);
        }

        fn main() {
            show::<3usize>();
        }
        "#,
        "3",
    );
}

#[test]
fn const_arg_hex_literal() {
    assert_output(
        r#"
        fn show<const N: usize>() {
            println!("{}", N);
        }

        fn main() {
            show::<0x10>();
        }
        "#,
        "16",
    );
}

#[test]
fn const_arg_in_braces() {
    assert_output(
        r#"
        fn show<const N: usize>() {
            println!("{}", N);
        }

        fn main() {
            show::<{ 4 }>();
        }
        "#,
        "4",
    );
}

#[test]
fn const_param_arithmetic() {
    assert_output(
        r#"
        struct S<const N: usize>(u32);

        impl<const N: usize> S<N> {
            fn doubled(&self) -> usize {
                N * 2
            }

            fn big(&self) -> bool {
                N > 2
            }
        }

        fn main() {
            let s = S::<3>(0);
            println!("{}", s.doubled());
            println!("{}", s.big());
        }
        "#,
        "
        6
        true
        ",
    );
}

#[test]
fn const_param_forwarded_to_callee() {
    assert_output(
        r#"
        fn inner<const N: usize>() {
            println!("{}", N);
        }

        fn outer<const N: usize>() {
            inner::<N>();
        }

        fn main() {
            outer::<9>();
        }
        "#,
        "9",
    );
}

#[test]
fn const_param_in_struct_field_type() {
    assert_output(
        r#"
        struct Inner<const N: usize>(u32);

        struct Outer(Inner<3>);

        impl<const N: usize> Inner<N> {
            fn n(&self) -> usize {
                N
            }
        }

        fn main() {
            let o = Outer(Inner::<3>(1));
            println!("{}", o.0.n());
        }
        "#,
        "3",
    );
}

#[test]
fn mixed_type_and_const_params() {
    assert_output(
        r#"
        struct S<T, const N: usize>(T);

        impl<T, const N: usize> S<T, N> {
            fn n(&self) -> usize {
                N
            }
        }

        fn main() {
            let s = S::<u32, 3>(1);
            println!("{}", s.n());
            println!("{}", s.0);
        }
        "#,
        "
        3
        1
        ",
    );
}

// TODO: enforce ordering: types must come before consts.
#[test]
fn const_param_declared_before_type_param() {
    assert_output(
        r#"
        struct S<const N: usize, T>(T);

        impl<const N: usize, T> S<N, T> {
            fn n(&self) -> usize {
                N
            }
        }

        fn main() {
            let s = S::<3, u32>(1);
            println!("{}", s.n());
            println!("{}", s.0);
        }
        "#,
        "
        3
        1
        ",
    );
}

#[test]
fn enum_const_generics() {
    assert_output(
        r#"
        enum E<const N: usize> {
            A,
            B,
        }

        impl<const N: usize> E<N> {
            fn n(&self) -> usize {
                N
            }
        }

        fn main() {
            let e = E::<5>::A;
            let f = E::B::<5>;
            println!("{}", e.n());
            println!("{}", f.n());
        }
        "#,
        "
        5
        5
        ",
    );
}

#[test]
fn trait_impl_for_const_generic_struct() {
    assert_output(
        r#"
        struct S<const N: usize>(u32);

        trait Tr {
            fn describe(&self);
        }

        impl<const N: usize> Tr for S<N> {
            fn describe(&self) {
                println!("{}", N);
            }
        }

        fn main() {
            let s = S::<6>(0);
            s.describe();
        }
        "#,
        "6",
    );
}

#[test]
fn trait_with_const_param() {
    assert_output(
        r#"
        trait Tr<const N: usize> {
            fn n(&self) -> usize {
                N
            }
        }

        struct S;

        impl Tr<3> for S {}

        fn main() {
            let s = S;
            println!("{}", s.n());
        }
        "#,
        "3",
    );
}

#[test]
fn distinct_const_args_are_distinct_types() {
    assert_output(
        r#"
        struct S<const N: usize>(u32);

        impl<const N: usize> S<N> {
            fn n(&self) -> usize {
                N
            }
        }

        fn main() {
            println!("{}", S::<1>(0).n());
            println!("{}", S::<2>(0).n());
        }
        "#,
        "
        1
        2
        ",
    );
}

#[test]
fn const_arg_in_qself_path() {
    assert_output(
        r#"
        struct S<const N: usize>(u32);

        impl<const N: usize> S<N> {
            fn n() -> usize {
                N
            }
        }

        fn main() {
            println!("{}", <S<2>>::n());
            println!("{}", S::<4>::n());
        }
        "#,
        "
        2
        4
        ",
    );
}

#[test]
fn const_param_inferred_from_annotation() {
    assert_output(
        r#"
        struct S<const N: usize>(u32);

        impl<const N: usize> S<N> {
            fn n(&self) -> usize {
                N
            }
        }

        fn main() {
            let s: S<7> = S(1);
            println!("{}", s.n());
        }
        "#,
        "7",
    );
}

#[test]
fn const_param_inferred_from_argument() {
    assert_output(
        r#"
        struct S<const N: usize>(u32);

        fn take<const N: usize>(s: S<N>) -> usize {
            N
        }

        fn main() {
            println!("{}", take(S::<5>(1)));
        }
        "#,
        "5",
    );
}

#[test]
fn const_param_inferred_from_return_type() {
    assert_output(
        r#"
        struct S<const N: usize>(u32);

        impl<const N: usize> S<N> {
            fn n(&self) -> usize {
                N
            }
        }

        fn make<const N: usize>() -> S<N> {
            S(0)
        }

        fn main() {
            let s: S<4> = make();
            println!("{}", s.n());
        }
        "#,
        "4",
    );
}

// A bare `S` in type position is allowed only because every parameter has a default, and
// resolves to `S<4>` — which is why passing an `S::<4>` value type-checks here.
#[test]
fn const_param_default() {
    assert_output(
        r#"
        struct S<const N: usize = 4>(u32);

        impl<const N: usize> S<N> {
            fn n(&self) -> usize {
                N
            }
        }

        fn take(s: S) -> usize {
            s.n()
        }

        fn main() {
            println!("{}", take(S::<4>(1)));
        }
        "#,
        "4",
    );
}

#[test]
fn const_param_default_overridden() {
    assert_output(
        r#"
        struct S<const N: usize = 4>(u32);

        impl<const N: usize> S<N> {
            fn n(&self) -> usize {
                N
            }
        }

        fn main() {
            let s = S::<7>(1);
            println!("{}", s.n());
        }
        "#,
        "7",
    );
}

#[test]
fn const_arg_bool_mismatch() {
    assert_error!(
        r#"
        fn show<const N: usize>() {
            println!("{}", N);
        }

        fn main() {
            show::<true>();
        }
        "#,
        rustc: [
            "mismatched types",
            "expected `usize`, found `bool`",
        ],
        @"
    Error: expected type `usize`, provided `bool`
       ╭─[ main.rs:6:12 ]
       │
     6 │     show::<true>();
       │            ──┬─
       │              ╰─── type mismatch
    ───╯
    "
    );
}

#[test]
fn const_arg_char_mismatch() {
    assert_error!(
        r#"
        fn show<const N: usize>() {
            println!("{}", N);
        }

        fn main() {
            show::<'a'>();
        }
        "#,
        rustc: [
            "mismatched types",
            "expected `usize`, found `char`",
        ],
        @"
    Error: expected type `usize`, provided `char`
       ╭─[ main.rs:6:12 ]
       │
     6 │     show::<'a'>();
       │            ─┬─
       │             ╰─── type mismatch
    ───╯
    "
    );
}

#[test]
fn const_arg_integer_for_bool_param() {
    assert_error!(
        r#"
        fn show<const B: bool>() {
            println!("{}", B);
        }

        fn main() {
            show::<2>();
        }
        "#,
        rustc: [
            "mismatched types",
            "expected `bool`, found integer",
        ],
        @"
    Error: expected type `bool`, provided integer
       ╭─[ main.rs:6:12 ]
       │
     6 │     show::<2>();
       │            ┬
       │            ╰── type mismatch
    ───╯
    "
    );
}

#[test]
fn const_arg_suffix_mismatch() {
    assert_error!(
        r#"
        fn show<const N: usize>() {
            println!("{}", N);
        }

        fn main() {
            show::<3u32>();
        }
        "#,
        rustc: [
            "mismatched types",
            "expected `usize`, found `u32`",
        ],
        @"
    Error: expected type `usize`, provided `u32`
       ╭─[ main.rs:6:12 ]
       │
     6 │     show::<3u32>();
       │            ──┬─
       │              ╰─── type mismatch
    ───╯
    "
    );
}

#[test]
fn const_arg_out_of_range() {
    assert_error!(
        r#"
        fn show<const N: u8>() {
            println!("{}", N);
        }

        fn main() {
            show::<300>();
        }
        "#,
        rustc: "literal out of range for `u8`",
        @"
    Error: invalid literal for integer type `u8`
       ╭─[ main.rs:6:12 ]
       │
     6 │     show::<300>();
       │            ─┬─
       │             ╰─── invalid literal
    ───╯
    "
    );
}

#[test]
fn const_arg_negative_for_unsigned_param() {
    assert_error!(
        r#"
        fn show<const N: usize>() {
            println!("{}", N);
        }

        fn main() {
            show::<-1>();
        }
        "#,
        rustc: "cannot apply unary operator `-` to type `usize`",
        @"
    Error: invalid literal for integer type `usize`
       ╭─[ main.rs:6:12 ]
       │
     6 │     show::<-1>();
       │            ─┬
       │             ╰── invalid literal
    ───╯
    "
    );
}

#[test]
fn const_arg_too_few() {
    assert_error!(
        r#"
        struct S<const A: usize, const B: usize>(u32);

        fn main() {
            let s = S::<1>(0);
        }
        "#,
        rustc: "struct takes 2 generic arguments but 1 generic argument was supplied",
        @"
    Error: expected 2 parameters, provided 1
       ╭─[ main.rs:4:14 ]
       │
     4 │     let s = S::<1>(0);
       │              ──┬──
       │                ╰──── invalid number of generic arguments
    ───╯
    "
    );
}

#[test]
fn const_arg_too_many() {
    assert_error!(
        r#"
        struct S<const A: usize>(u32);

        fn main() {
            let s = S::<1, 2>(0);
        }
        "#,
        rustc: "struct takes 1 generic argument but 2 generic arguments were supplied",
        @"
    Error: expected 1 parameter, provided 2
       ╭─[ main.rs:4:14 ]
       │
     4 │     let s = S::<1, 2>(0);
       │              ────┬───
       │                  ╰───── invalid number of generic arguments
    ───╯
    "
    );
}

#[test]
fn const_arg_too_many_with_default() {
    assert_error!(
        r#"
        struct S<const A: usize, const B: usize = 2>(u32);

        fn main() {
            let s = S::<1, 2, 3>(0);
        }
        "#,
        rustc: "struct takes at most 2 generic arguments but 3 generic arguments were supplied",
        @"
    Error: expected from 1 to 2 parameters, provided 3
       ╭─[ main.rs:4:14 ]
       │
     4 │     let s = S::<1, 2, 3>(0);
       │              ─────┬─────
       │                   ╰─────── invalid number of generic arguments
    ───╯
    "
    );
}

#[test]
fn const_arg_missing_generics() {
    assert_error!(
        r#"
        struct S<const N: usize>(u32);

        fn take(s: S) -> u32 {
            s.0
        }

        fn main() {
            println!("{}", take(S::<1>(0)));
        }
        "#,
        rustc: fail,
        @"
    Error: missing generics for struct `S`
       ╭─[ main.rs:3:12 ]
       │
     3 │ fn take(s: S) -> u32 {
       │            ┬
       │            ╰── expected 1 generic argument
    ───╯
    "
    );
}

#[test]
fn const_arg_for_type_param() {
    assert_error!(
        r#"
        struct S<T>(T);

        fn main() {
            let s = S::<1>(0);
        }
        "#,
        rustc: "constant provided when a type was expected",
        @"
    Error: expected a type parameter, provided const
       ╭─[ main.rs:4:17 ]
       │
     4 │     let s = S::<1>(0);
       │                 ┬
       │                 ╰── parameter kind mismatch
    ───╯
    "
    );
}

#[test]
fn type_arg_for_const_param() {
    assert_error!(
        r#"
        struct S<const N: usize>(u32);

        fn main() {
            let s = S::<u32>(0);
        }
        "#,
        rustc: "type provided when a constant was expected",
        @"
    Error: cannot find `u32` in current scope
       ╭─[ main.rs:4:17 ]
       │
     4 │     let s = S::<u32>(0);
       │                 ─┬─
       │                  ╰─── not found
    ───╯
    "
    );
}

#[test]
fn const_arg_block_with_semicolon() {
    assert_error!(
        r#"
        fn show<const N: usize>() {
            println!("{}", N);
        }

        fn main() {
            show::<
                {
                    4;
                },
            >();
        }
        "#,
        rustc: "mismatched types",
        @"
    Error: expected type `usize`, provided `()`
       ╭─[ main.rs:7:9 ]
       │
     7 │ ╭─▶         {
       ┆ ┆
     9 │ ├─▶         },
       │ │
       │ ╰──────────────── type mismatch
    ───╯
    "
    );
}

/// A const argument is an anonymous const, so a block with statements in it is a const body
/// like any other -- scope initialization builds it, and it gets its own scope.
#[test]
fn const_arg_multi_statement_block() {
    assert_output(
        r#"
        fn show<const N: usize>() {
            println!("{}", N);
        }

        fn main() {
            show::<
                {
                    let x = 4;
                    x
                },
            >();
        }
        "#,
        "4",
    );
}

#[test]
fn const_param_default_mismatch() {
    assert_error!(
        r#"
        struct S<const N: usize = 4>(u32);

        fn take(s: S) -> u32 {
            s.0
        }

        fn main() {
            println!("{}", take(S::<5>(1)));
        }
        "#,
        rustc: [
            "mismatched types",
            "expected `4`, found `5`",
        ],
        @r#"
    Error: type mismatch: expected `crate::S<4>`, provided `crate::S<5>`
       ╭─[ main.rs:8:25 ]
       │
     8 │     println!("{}", take(S::<5>(1)));
       │                         ────┬────
       │                             ╰────── expected `4`, provided `5`
    ───╯
    "#
    );
}

#[test]
fn conflicting_inferred_const_args() {
    assert_error!(
        r#"
        struct S<const N: usize>(u32);

        fn main() {
            let s: S<3> = S::<2>(1);
        }
        "#,
        rustc: [
            "mismatched types",
            "expected `3`, found `2`",
        ],
        @"
    Error: type mismatch: expected `crate::S<3>`, provided `crate::S<2>`
       ╭─[ main.rs:4:19 ]
       │
     4 │     let s: S<3> = S::<2>(1);
       │            ──┬─   ────┬────
       │              │        ╰────── expected `3`, provided `2`
       │              │
       │              ╰─────────────── expected due to this
    ───╯
    "
    );
}

#[test]
fn const_param_cannot_infer() {
    assert_error!(
        r#"
        fn show<const N: usize>() -> usize {
            N
        }

        fn main() {
            println!("{}", show());
        }
        "#,
        rustc: [
            "type annotations needed",
            "cannot infer the value of the const parameter `N` declared on the function `show`",
        ],
        @r#"
    Error: type annotations needed: cannot infer generic parameter `N` of function `show`
       ╭─[ main.rs:6:20 ]
       │
     6 │     println!("{}", show());
       │                    ──┬─
       │                      ╰─── consider specifying the generic argument `N`
       │
       ├─[ main.rs:6:20 ]
       │
     1 │ fn show<const N: usize>() -> usize {
       │               ┬
       │               ╰── generic parameter defined here
    ───╯
    "#
    );
}

#[test]
fn generics_not_allowed_on_const_param() {
    assert_error!(
        r#"
        fn show<const N: usize>() {
            println!("{}", N::<3>);
        }

        fn main() {
            show::<3>();
        }
        "#,
        rustc: "const parameter takes 0 generic arguments but 1 generic argument was supplied",
        @r#"
    Error: const arguments are not allowed on const parameter `N`
       ╭─[ main.rs:2:21 ]
       │
     2 │     println!("{}", N::<3>);
       │                     ──┬──
       │                       ╰──── not allowed
    ───╯
    "#
    );
}

#[test]
fn disallows_descending_into_const_param() {
    assert_error!(
        r#"
        fn show<const N: usize>() {
            println!("{}", N::MAX);
        }

        fn main() {
            show::<3>();
        }
        "#,
        rustc: "cannot find type `N` in this scope",
        @r#"
    Error: cannot find `N` in current scope
       ╭─[ main.rs:2:20 ]
       │
     2 │     println!("{}", N::MAX);
       │                    ┬
       │                    ╰── not found
    ───╯
    "#
    );
}

#[test]
fn disallows_const_param_in_ident_pattern() {
    assert_error!(
        r#"
        fn show<const N: usize>(x: usize) {
            match x {
                N => println!("{}", 1),
                _ => println!("{}", 2),
            }
        }

        fn main() {
            show::<3>(3);
        }
        "#,
        rustc: "constant parameters cannot be referenced in patterns",
        @r#"
    Error: const parameters cannot be referenced in patterns
       ╭─[ main.rs:3:9 ]
       │
     3 │         N => println!("{}", 1),
       │         ┬
       │         ╰── can't be used in patterns
    ───╯
    "#
    );
}

#[test]
fn disallows_const_param_in_tuple_struct_pattern() {
    assert_error!(
        r#"
        fn show<const N: usize>(x: usize) {
            match x {
                N(a) => println!("{}", a),
                _ => println!("{}", 2),
            }
        }

        fn main() {
            show::<3>(3);
        }
        "#,
        rustc: fail,
        @r#"
    Error: expected tuple struct or tuple variant, found const parameter `N`
       ╭─[ main.rs:3:9 ]
       │
     3 │         N(a) => println!("{}", a),
       │         ──┬─
       │           ╰─── not a valid pattern
    ───╯
    "#
    );
}

#[test]
fn method_turbofish_with_const_arg() {
    assert_output(
        r#"
        struct S(u32);

        impl S {
            fn get<const N: usize>(&self) -> usize {
                N
            }
        }

        fn main() {
            let s = S(0);
            println!("{}", s.get::<3>());
        }
        "#,
        "3",
    );
}

#[test]
fn method_turbofish_too_many_const_args() {
    assert_error!(
        r#"
        struct S(u32);

        impl S {
            fn get<const N: usize>(&self) -> usize {
                N
            }
        }

        fn main() {
            let s = S(0);
            println!("{}", s.get::<1, 2>());
        }
        "#,
        rustc: "method takes 1 generic argument but 2 generic arguments were supplied",
        @r#"
    Error: expected 1 parameter, provided 2
        ╭─[ main.rs:11:25 ]
        │
     11 │     println!("{}", s.get::<1, 2>());
        │                         ────┬───
        │                             ╰───── invalid number of generic arguments
    ────╯
    "#
    );
}

#[test]
fn method_turbofish_const_arg_for_type_param() {
    assert_error!(
        r#"
        struct S(u32);

        impl S {
            fn get<T>(&self, v: T) -> T {
                v
            }
        }

        fn main() {
            let s = S(0);
            println!("{}", s.get::<3>(5u32));
        }
        "#,
        rustc: "constant provided when a type was expected",
        @r#"
    Error: expected a type parameter, provided const
        ╭─[ main.rs:11:28 ]
        │
     11 │     println!("{}", s.get::<3>(5u32));
        │                            ┬
        │                            ╰── parameter kind mismatch
    ────╯
    "#
    );
}

#[test]
fn const_arg_inferred_placeholder() {
    assert_output(
        r#"
        struct S<const N: usize>(u32);

        impl<const N: usize> S<N> {
            fn n(&self) -> usize {
                N
            }
        }

        fn main() {
            let s: S<_> = S::<3>(1);
            println!("{}", s.n());
        }
        "#,
        "3",
    );
}

#[test]
fn trait_default_method_with_own_const_param() {
    assert_output(
        r#"
        trait Tr {
            fn get<const N: usize>(&self) -> usize {
                N
            }
        }

        struct S;

        impl Tr for S {}

        fn main() {
            let s = S;
            println!("{}", s.get::<4>());
        }
        "#,
        "4",
    );
}

#[test]
fn named_struct_literal_const_param_from_annotation() {
    assert_output(
        r#"
        struct S<const N: usize> {
            x: u32,
        }

        impl<const N: usize> S<N> {
            fn n(&self) -> usize {
                N
            }
        }

        fn main() {
            let s: S<3> = S { x: 1 };
            println!("{}", s.n());
        }
        "#,
        "3",
    );
}

#[test]
fn named_struct_literal_const_param_from_use() {
    assert_output(
        r#"
        struct S<const N: usize> {
            x: u32,
        }

        fn take(s: S<5>) -> u32 {
            s.x
        }

        fn main() {
            let s = S { x: 1 };
            println!("{}", take(s));
        }
        "#,
        "1",
    );
}

// A const parameter that nothing pins down used to slip through: the literal type-checked
// with the parameter still unresolved and only failed later, at execution time, and only
// if the value was ever read.
#[test]
fn named_struct_literal_cannot_infer_const_param() {
    assert_error!(
        r#"
        struct S<const N: usize> {
            x: u32,
        }

        fn main() {
            let s = S { x: 1 };
            println!("{}", s.x);
        }
        "#,
        rustc: [
            "type annotations needed for `S<_>`",
            "required by this const generic parameter in `S`",
        ],
        @"
    Error: type annotations needed: cannot infer generic parameter `N` of struct `crate::S`
       ╭─[ main.rs:6:13 ]
       │
     6 │     let s = S { x: 1 };
       │             ┬
       │             ╰── consider specifying the generic argument `N`
       │
       ├─[ main.rs:6:13 ]
       │
     1 │ struct S<const N: usize> {
       │                ┬
       │                ╰── generic parameter defined here
    ───╯
    "
    );
}

#[test]
fn tuple_struct_cannot_infer_const_param() {
    assert_error!(
        r#"
        struct S<const N: usize>(u32);

        fn main() {
            let s = S(1);
            println!("{}", s.0);
        }
        "#,
        rustc: [
            "type annotations needed for `S<_>`",
            "required by this const generic parameter in `S`",
        ],
        @"
    Error: type annotations needed: cannot infer generic parameter `N` of function `S`
       ╭─[ main.rs:4:13 ]
       │
     4 │     let s = S(1);
       │             ┬
       │             ╰── consider specifying the generic argument `N`
       │
       ├─[ main.rs:4:13 ]
       │
     1 │ struct S<const N: usize>(u32);
       │                ┬
       │                ╰── generic parameter defined here
    ───╯
    "
    );
}

// An expression in type position -- an array length or a const generic argument -- is an
// anonymous const: scope initialization builds its body, and evaluation runs it the way a
// `const` item's initializer is run. So anything a const initializer may be, one of these may
// be too. The tests below pin the forms down one at a time.

#[test]
fn const_arg_arithmetic() {
    assert_output(
        r#"
        fn show<const N: usize>() {
            println!("{}", N);
        }

        fn main() {
            show::<{ 1 + 1 }>();
            show::<{ 2 * 3 }>();
        }
        "#,
        "
        2
        6
        ",
    );
}

#[test]
fn const_arg_names_a_const_item() {
    assert_output(
        r#"
        const K: usize = 3;

        fn show<const N: usize>() {
            println!("{}", N);
        }

        fn main() {
            show::<K>();
            show::<{ K + 1 }>();
        }
        "#,
        "
        3
        4
        ",
    );
}

#[test]
fn const_arg_names_an_associated_const() {
    assert_output(
        r#"
        struct V;

        impl V {
            const K: usize = 4;
        }

        fn show<const N: usize>() {
            println!("{}", N);
        }

        fn main() {
            show::<{ V::K }>();
        }
        "#,
        "4",
    );
}

#[test]
fn const_arg_calls_size_of() {
    assert_output(
        r#"
        fn show<const N: usize>() {
            println!("{}", N);
        }

        fn main() {
            show::<{ core::mem::size_of::<u64>() }>();
        }
        "#,
        "8",
    );
}

#[test]
fn const_arg_with_an_impl_block() {
    assert_output(
        r#"
        fn show<const N: usize>() {
            println!("{}", N);
        }

        fn main() {
            show::<
                {
                    struct X;
                    impl X {
                        const N: usize = 6;
                    }
                    X::N
                },
            >();
        }
        "#,
        "6",
    );
}

#[test]
fn const_arg_with_an_if() {
    assert_output(
        r#"
        fn show<const N: usize>() {
            println!("{}", N);
        }

        fn main() {
            show::<{ if 1 < 2 { 7 } else { 9 } }>();
        }
        "#,
        "7",
    );
}

#[test]
fn const_arg_bool_expression() {
    assert_output(
        r#"
        fn show<const B: bool>() {
            println!("{}", B);
        }

        fn main() {
            show::<{ 1 < 2 }>();
        }
        "#,
        "true",
    );
}

#[test]
fn const_arg_char_expression() {
    assert_output(
        r#"
        const C: char = 'x';

        fn show<const C: char>() {
            println!("{}", C);
        }

        fn main() {
            show::<{ C }>();
        }
        "#,
        "x",
    );
}

/// The same tokens in the same scope, for two parameters of different types: the memo that
/// keeps an evaluation from being repeated has to tell the two apart.
#[test]
fn const_args_with_the_same_tokens_and_different_types() {
    assert_output(
        r#"
        fn show<const N: usize, const M: u8>() {
            println!("{}", N);
            println!("{}", M);
        }

        fn main() {
            show::<{ 1 + 1 }, { 1 + 1 }>();
        }
        "#,
        "
        2
        2
        ",
    );
}

#[test]
fn array_length_arithmetic() {
    assert_output(
        r#"
        fn f(a: [u8; 1 + 1]) -> usize {
            a.len()
        }

        fn main() {
            println!("{}", f([0, 0]));
        }
        "#,
        "2",
    );
}

#[test]
fn array_length_names_a_const_item() {
    assert_output(
        r#"
        const K: usize = 3;

        fn f(a: [u8; K]) -> usize {
            a.len()
        }

        fn main() {
            println!("{}", f([0, 0, 0]));
        }
        "#,
        "3",
    );
}

#[test]
fn array_length_calls_size_of() {
    assert_output(
        r#"
        fn f(a: [u8; core::mem::size_of::<u64>()]) -> usize {
            a.len()
        }

        fn main() {
            println!("{}", f([0; 8]));
        }
        "#,
        "8",
    );
}

/// The shape `core` uses most: an associated function whose argument is
/// `[u8; size_of::<Self>()]`.
#[test]
fn array_length_calls_size_of_self() {
    assert_output(
        r#"
        struct V(u32);

        impl V {
            fn f(a: [u8; core::mem::size_of::<Self>()]) -> usize {
                a.len()
            }
        }

        fn main() {
            println!("{}", V::f([0; 4]));
        }
        "#,
        "4",
    );
}

#[test]
fn array_length_in_a_struct_field() {
    assert_output(
        r#"
        struct S {
            data: [u8; 2 * 2],
        }

        fn main() {
            let s = S { data: [0; 4] };
            println!("{}", s.data.len());
        }
        "#,
        "4",
    );
}

#[test]
fn repeat_length_names_a_const_item() {
    assert_output(
        r#"
        const K: usize = 3;

        fn main() {
            let a = [7u8; K];
            println!("{}", a.len());
            println!("{}", a[2]);
        }
        "#,
        "
        3
        7
        ",
    );
}

#[test]
fn array_length_cannot_use_const_param() {
    assert_error!(
        r#"
        fn f<const N: usize>(a: [u8; N + 1]) {
            println!("{}", a.len());
        }

        fn main() {
            f::<2>([0; 3]);
        }
        "#,
        rustc: fail,
        @r"
    Error: generic parameters may not be used in const operations
       ╭─[ main.rs:1:30 ]
       │
     1 │ fn f<const N: usize>(a: [u8; N + 1]) {
       │                              ┬
       │                              ╰── not allowed
    ───╯
    "
    );
}

/// A type parameter is rejected too, but by inference rather than by the check above: the
/// turbofish never resolves it, so it never reaches the analysed body as a parameter.
#[test]
fn array_length_cannot_use_type_param() {
    assert_error!(
        r#"
        fn f<T>(a: [u8; core::mem::size_of::<T>()]) {
            println!("{}", a.len());
        }

        fn main() {
            f::<u32>([0; 4]);
        }
        "#,
        rustc: "generic parameters may not be used in const operations",
        @"
    Error: type annotations needed: cannot infer generic parameter `T` of function `size_of`
            ╭─[ main.rs:1:17 ]
            │
          1 │ fn f<T>(a: [u8; core::mem::size_of::<T>()]) {
            │                 ───────────┬───────────
            │                            ╰───────────── consider specifying the generic argument `T`
            │
            ├─[ core.rs:999:9 ]
            │
            │     pub const fn size_of<T>() -> usize { <T as SizedTypeProperties>::SIZE }
            │                          ┬
            │                          ╰── generic parameter defined here
    ────────╯
    "
    );
}

#[test]
fn array_length_names_a_const_item_of_the_wrong_type() {
    assert_error!(
        r#"
        const K: u8 = 3;

        fn f(a: [u8; K]) {
            println!("{}", a.len());
        }

        fn main() {
            f([0; 3]);
        }
        "#,
        rustc: [
            "mismatched types",
            "expected `usize`, found `u8`",
        ],
        @r"
    Error: expected type `usize`, provided `u8`
       ╭─[ main.rs:3:14 ]
       │
     3 │ fn f(a: [u8; K]) {
       │              ┬
       │              ╰── type mismatch
    ───╯
    "
    );
}

/// A length that asks for the size of the very type being defined. Caught where the struct's
/// own definition is already in progress, before the const argument's own cycle check.
#[test]
fn array_length_cannot_depend_on_its_own_type() {
    assert_error!(
        r#"
        struct S([u8; core::mem::size_of::<S>()]);

        fn main() {
            let s = S([0; 8]);
            println!("{}", s.0.len());
        }
        "#,
        rustc: "cycle detected when evaluating type-level constant",
        @r"
    Error: cannot resolve struct `crate::S` because it depends on itself
       ╭─[ main.rs:1:8 ]
       │
     1 │ struct S([u8; core::mem::size_of::<S>()]);
       │        ┬
       │        ╰── cyclic definition
    ───╯
    "
    );
}
