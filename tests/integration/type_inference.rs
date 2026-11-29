use crate::{assert_error, runner::assert_output};

#[test]
fn default_int_type() {
    assert_output(
        r#"
        fn main() {
            let x = 42;
            println!("{}", x);
        }
        "#,
        "42",
    );
}

#[test]
fn infer_int_arg_type() {
    assert_output(
        r#"
        fn x(arg: u64) {
            println!("{}", arg);
        }
        fn main() {
            x(1_000_000_000_000);
        }
        "#,
        "1000000000000",
    );
}

#[test]
fn infer_int_return_type() {
    assert_output(
        r#"
        fn x() -> u64 {
            1
        }
        fn main() {
            println!("{}", x());
        }
        "#,
        "1",
    );
}

#[test]
fn inferred_type_placeholder() {
    assert_output(
        r#"
        fn main() {
            let x: _ = 1;
            println!("{}", x);
        }
        "#,
        "1",
    );
}

#[test]
fn inferred_generic_argument_placeholder() {
    assert_output(
        r#"
        struct S<T>(T);
        fn main() {
            let x: S<_> = S(1_u32);
            println!("{}", x.0);
        }
        "#,
        "1",
    );
}

#[test]
fn infer_struct_fields_from_return_type() {
    assert_output(
        r#"
        struct S<T> { field: T }

        fn none<T>() -> Option<T> {
            None
        }

        fn f() -> S<Option<u32>> {
            S { field: none() }
        }
        fn main() {
            println_old!("{}", f());
        }
        "#,
        "S { field: None }",
    );
}

/// A method's return type that is a projection on the method's own parameter is bound to
/// the call before the argument settles that parameter. The projection is the only place
/// the parameter occurs in it, so binding it there would leave nothing to recover it from.
#[test]
fn infer_method_param_behind_projection_in_return_type() {
    assert_output(
        r#"
        trait Idx {
            type Output;
            fn get(self, s: &[u8]) -> &Self::Output;
        }
        impl Idx for usize {
            type Output = u8;
            fn get(self, s: &[u8]) -> &u8 {
                &s[self]
            }
        }
        struct W([u8; 3]);
        impl W {
            fn get<I: Idx>(&self, index: I) -> &I::Output {
                index.get(&self.0)
            }
        }
        fn main() {
            let w = W([1, 2, 3]);
            println!("{}", w.get(1usize));
        }
        "#,
        "2",
    );
}

/// With two impls of `Tr<T>` for `S`, the method resolves to the trait's declaration with
/// `T` left open, and its return type is `<S as Tr<_>>::Output` until the argument picks
/// the impl.
#[test]
fn infer_trait_param_behind_projection_in_return_type() {
    assert_output(
        r#"
        trait Tr<T> {
            type Output;
            fn m(self, t: T) -> Self::Output;
        }
        struct S;
        impl Tr<u8> for S {
            type Output = u32;
            fn m(self, t: u8) -> u32 {
                1
            }
        }
        impl Tr<u16> for S {
            type Output = u64;
            fn m(self, t: u16) -> u64 {
                2
            }
        }
        fn main() {
            println!("{}", S.m(1u16));
        }
        "#,
        "2",
    );
}

#[test]
fn infer_generic_argument_from_expected_type() {
    assert_output(
        r#"
        fn make<T: Default>() -> T {
            T::default()
        }

        fn id<T>(x: T) -> T {
            x
        }

        fn main() {
            let x: u8 = make();
            let y: (u8, u64) = (id(1), make());
            let z: Option<u16> = Some(id(7));
            println!("{} {} {}", x, y.0, y.1);
            if let Some(v) = z {
                println!("{}", v);
            }
        }
        "#,
        "
        0 1 0
        7
        ",
    );
}

#[test]
fn if_branches_coerce_to_expected_type() {
    assert_output(
        r#"
        fn first(items: &[u8]) -> u8 {
            items[0]
        }

        fn pick(c: bool, a: &[u8; 2], b: &[u8; 3]) -> u8 {
            let r: &[u8] = if c { a } else { b };
            first(r)
        }

        fn main() {
            println!("{}", pick(true, &[1, 2], &[3, 4, 5]));
            println!("{}", pick(false, &[1, 2], &[3, 4, 5]));
        }
        "#,
        "
        1
        3
        ",
    );
}

#[test]
fn loop_without_break_is_never() {
    assert_output(
        r#"
        fn forever() -> u32 {
            loop {}
        }

        fn main() {
            let _f: fn() -> u32 = forever;
            println!("ok");
        }
        "#,
        "ok",
    );
}

#[test]
fn let_else_must_diverge() {
    assert_error!(
        r#"
        fn main() {
            let v: Option<u8> = None;
            let Some(x) = v else { println!("no") };
            println!("{}", x);
        }
        "#,
        @r#"
    Error: `else` clause of `let...else` does not diverge
       ╭─[ main.rs:3:26 ]
       │
     3 │     let Some(x) = v else { println!("no") };
       │                          ─────────┬────────
       │                                   ╰────────── expected `!`: this block has to `return`, `break`, `continue` or panic
    ───╯
    "#
    );
}
