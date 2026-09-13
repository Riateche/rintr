use crate::{assert_error, runner::assert_output};

#[test]
fn type_alias_basic() {
    assert_output(
        r#"
        struct S(u32);
        type T = S;

        fn main() {
            let a: S = S(1);
            let b: T = S(2);
            println!("{}", a);
            println!("{}", b);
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
        struct S<T> { value: T }
        type A = S<u32>;

        fn main() {
            let a = A { value: 1 };
            println!("{}", a);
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
