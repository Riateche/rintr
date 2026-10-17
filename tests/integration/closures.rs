use crate::runner::assert_output;

#[test]
fn simple_closure() {
    assert_output(
        r#"
        fn main() {
            let a = || 1;
            println!("{}", a());
        }
        "#,
        "
        1
        ",
    );
}

#[test]
fn closure_with_arg() {
    assert_output(
        r#"
        fn main() {
            let a = |x| x + 1;
            println!("{}", a(2));
        }
        "#,
        "
        3
        ",
    );
}

#[test]
fn closure_with_local() {
    assert_output(
        r#"
        fn main() {
            let a = |x| {
                let t = x + 1;
                t
            };
            println!("{}", a(2));
        }
        "#,
        "
        3
        ",
    );
}

#[test]
fn closure_with_capture() {
    assert_output(
        r#"
        fn main() {
        let b = 3;
            let a = |x| x + b;
            println!("{}", a(2));
        }
        "#,
        "
        5
        ",
    );
}

#[test]
fn closure_capture_by_ref_multiple_uses() {
    assert_output(
        r#"
        struct S(u32);

        impl S {
            fn get(&self) -> u32 {
                self.0
            }
        }

        fn main() {
            let s = S(2);
            let c = |x| {
                let mut sum = x;
                sum += s.get();
                sum += s.get();
                sum
            };
            println!("{}", c(1u32));
            println!("{}", s.get());
        }
        "#,
        "
        5
        2
        ",
    );
}
