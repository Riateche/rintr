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
