use crate::runner::assert_output;

#[test]
fn struct_drop_at_the_end() {
    assert_output(
        r#"
        struct S(u32);

        impl Drop for S {
            fn drop(&mut self) {
                println!("{}", 1);
            }
        }

        fn main() {
            let s = S(0);
        }
        "#,
        "
        1
        ",
    );
}

#[test]
fn struct_drop_after_move() {
    assert_output(
        r#"
        struct S(u32);

        impl Drop for S {
            fn drop(&mut self) {
                println!("{}", 1);
            }
        }

        fn main() {
            let s = S(0);
            let t = s;
        }
        "#,
        "
        1
        ",
    );
}

#[test]
fn struct_drop_in_fn() {
    assert_output(
        r#"
        struct S(u32);

        fn f(s: S) {
            println!("{}", &s);
        }

        impl Drop for S {
            fn drop(&mut self) {
                println!("{}", 1);
            }
        }

        fn main() {
            let s = S(55);
            f(s);
            println!("{}", 2);
        }
        "#,
        "
        S(55)
        1
        2
        ",
    );
}
