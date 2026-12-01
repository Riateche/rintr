use crate::{assert_error, runner::assert_output};

#[test]
fn type_alias_basic() {
    assert_output(
        r#"
        #[derive(Debug)]
        struct S(u32);
        type T = S;

        fn main() {
            let a: S = S(1);
            let b: T = S(2);
            println!("{:?}", a);
            println!("{:?}", b);
        }
        "#,
        "
        S(1)
        S(2)
        ",
    );
}

#[test]
fn type_alias_generic() {
    assert_output(
        r#"
        #[derive(Debug)]
        struct S<T> {
            value: T,
        }
        type A = S<u32>;

        fn main() {
            let a = A { value: 1 };
            println!("{:?}", a);
        }
        "#,
        "
        S { value: 1 }
        ",
    );
}

#[test]
fn type_alias_not_in_value_namespace() {
    assert_error!(
        r#"
        struct S(u32);
        type T = S;

        fn main() {
            T(1);
        }
        "#,
        rustc: "expected function, tuple struct or tuple variant, found type alias `T`",
        @"
    Error: cannot find `T` in current scope
       ╭─[ main.rs:5:5 ]
       │
     5 │     T(1);
       │     ┬
       │     ╰── not found
    ───╯
    "
    );
}

#[test]
fn type_alias_not_in_value_namespace2() {
    assert_error!(
        r#"
        struct S;
        type T = S;

        fn main() {
            T;
        }
        "#,
        rustc: "expected value, found type alias `T`",
        @"
    Error: cannot find `T` in current scope
       ╭─[ main.rs:5:5 ]
       │
     5 │     T;
       │     ┬
       │     ╰── not found
    ───╯
    "
    );
}

#[test]
fn type_alias_cycle() {
    // Resolving `A` needs `B`, which needs `A`. This used to deadlock: the memoization
    // slot's mutex was held across the recursive parse.
    assert_error!(
        r#"
        type A = B;
        type B = A;

        fn main() {
            let _x: A;
        }
        "#,
        rustc: "cycle detected when expanding type alias `A`",
        @"
    Error: cannot resolve type alias `crate::A` because it depends on itself
       ╭─[ main.rs:1:6 ]
       │
     1 │ type A = B;
       │      ┬
       │      ╰── cyclic definition
    ───╯
    "
    );
}

#[test]
fn type_alias_to_generic_struct() {
    assert_output(
        r#"
        struct S<T>(T);
        type Alias = S<u32>;

        fn main() {
            let a: Alias = S(1);
            println!("{}", a.0);
        }
        "#,
        "1",
    );
}

#[test]
fn type_alias_as_trait_impl_self_type() {
    assert_output(
        r#"
        struct S<T>(T);
        type Alias = S<u32>;

        trait Get {
            fn get(&self) -> u32;
        }

        impl Get for Alias {
            fn get(&self) -> u32 {
                self.0
            }
        }

        fn main() {
            let a: Alias = S(7);
            println!("{}", a.get());
        }
        "#,
        "7",
    );
}

#[test]
fn type_alias_generic_params() {
    assert_output(
        r#"
        struct S<T> {
            value: T,
        }
        type A<T> = S<T>;

        fn main() {
            let a: A<u32> = S { value: 1 };
            println!("{}", a.value);
            let b = A::<bool> { value: true };
            println!("{}", b.value);
        }
        "#,
        "
        1
        true
        ",
    );
}

#[test]
fn type_alias_generic_params_reordered() {
    assert_output(
        r#"
        struct Two<A, B> {
            a: A,
            b: B,
        }
        type Swapped<A, B> = Two<B, A>;

        fn main() {
            let s: Swapped<u32, bool> = Two { a: true, b: 2 };
            println!("{}", s.a);
            println!("{}", s.b);
        }
        "#,
        "
        true
        2
        ",
    );
}

#[test]
fn type_alias_generic_params_partially_applied() {
    assert_output(
        r#"
        struct Two<A, B> {
            a: A,
            b: B,
        }
        type HalfApplied<B> = Two<u8, B>;

        fn main() {
            let s: HalfApplied<bool> = Two { a: 3, b: false };
            println!("{}", s.a);
            println!("{}", s.b);
        }
        "#,
        "
        3
        false
        ",
    );
}

#[test]
fn type_alias_generic_params_nested() {
    assert_output(
        r#"
        struct S<T> {
            value: T,
        }
        type A<T> = S<T>;
        type Nested<T> = A<T>;

        fn main() {
            let n: Nested<u32> = S { value: 4 };
            println!("{}", n.value);
        }
        "#,
        "4",
    );
}

#[test]
fn type_alias_generic_param_of_tuple() {
    assert_output(
        r#"
        type Pair<T> = (T, T);

        fn main() {
            let p: Pair<u32> = (5, 6);
            println!("{}", p.0);
            println!("{}", p.1);
        }
        "#,
        "
        5
        6
        ",
    );
}

#[test]
fn type_alias_const_generic_param() {
    assert_output(
        r#"
        type Arr<const N: usize> = [u32; N];

        fn main() {
            let a: Arr<3> = [7, 8, 9];
            println!("{}", a[2]);
        }
        "#,
        "9",
    );
}

#[test]
fn type_alias_generic_param_default() {
    assert_output(
        r#"
        struct S<T> {
            value: T,
        }
        type A<T = u32> = S<T>;

        fn main() {
            let a: A = S { value: 10 };
            println!("{}", a.value);
            let b: A<bool> = S { value: true };
            println!("{}", b.value);
        }
        "#,
        "
        10
        true
        ",
    );
}

#[test]
fn type_alias_generic_param_in_associated_function_call() {
    assert_output(
        r#"
        struct S<T> {
            value: T,
        }

        impl<T> S<T> {
            fn new(value: T) -> Self {
                S { value }
            }
        }

        type A<T> = S<T>;

        fn main() {
            let a = A::<u32>::new(11);
            println!("{}", a.value);
        }
        "#,
        "11",
    );
}

#[test]
fn type_alias_generic_param_from_outer_param() {
    assert_output(
        r#"
        struct S<T> {
            value: T,
        }
        type A<T> = S<T>;

        fn unwrap<T>(x: A<T>) -> T {
            x.value
        }

        fn main() {
            println!("{}", unwrap(S { value: 12 }));
        }
        "#,
        "12",
    );
}

#[test]
fn type_alias_generic_param_as_trait_impl_self_type() {
    assert_output(
        r#"
        struct S<T>(T);
        type A<T> = S<T>;

        trait Get {
            fn get(&self) -> u32;
        }

        impl Get for A<u32> {
            fn get(&self) -> u32 {
                self.0
            }
        }

        fn main() {
            let a: A<u32> = S(13);
            println!("{}", a.get());
        }
        "#,
        "13",
    );
}

#[test]
fn type_alias_too_many_generic_arguments() {
    assert_error!(
        r#"
        struct S<T> {
            value: T,
        }
        type A<T> = S<T>;

        fn main() {
            let _a: A<u32, bool>;
        }
        "#,
        rustc: "type alias takes 1 generic argument but 2 generic arguments were supplied",
        @"
    Error: expected 1 parameter, provided 2
       ╭─[ main.rs:7:14 ]
       │
     7 │     let _a: A<u32, bool>;
       │              ─────┬─────
       │                   ╰─────── invalid number of generic arguments
    ───╯
    "
    );
}

#[test]
fn type_alias_missing_generic_arguments() {
    assert_error!(
        r#"
        struct S<T> {
            value: T,
        }
        type A<T> = S<T>;

        fn main() {
            let _a: A;
        }
        "#,
        rustc: fail,
        @"
    Error: missing generics for type alias `A`
       ╭─[ main.rs:7:13 ]
       │
     7 │     let _a: A;
       │             ┬
       │             ╰── expected 1 generic argument
    ───╯
    "
    );
}
