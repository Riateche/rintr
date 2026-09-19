use crate::runner::assert_output;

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
#[ignore]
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
            println!("{}", f());
        }
        "#,
        "S { field: None }",
    );
}
