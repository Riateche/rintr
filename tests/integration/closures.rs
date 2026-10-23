use crate::{assert_error, runner::assert_output};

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

#[test]
fn closure_capture_by_move() {
    assert_output(
        r#"
        struct S(u32);

        impl S {
            fn into_inner(self) -> u32 {
                self.0
            }
        }

        fn main() {
            let s = S(2);
            let c = |x| {
                x + s.into_inner()
            };
            println!("{}", c(1u32));
        }
        "#,
        "
        3
        ",
    );
}

#[test]
fn closure_capture_by_move_unavailable_after_use() {
    assert_error!(
        r#"
        struct S(u32);

        impl S {
            fn into_inner(self) -> u32 {
                self.0
            }
        }

        fn main() {
            let s = S(2);
            let c = |x| {
                x + s.into_inner()
            };
            println!("{}", c(1u32));
            println!("{}", s.0);
        }
        "#, @r#"
    Error: attempt to use `s.0` without initializing it
        ╭─[ main.rs:15:20 ]
        │
     15 │     println!("{}", s.0);
        │                    ─┬─
        │                     ╰─── uninitialized
    ────╯
    "#);
}

#[test]
fn closure_capture_by_move_cannot_be_called_twice() {
    assert_error!(
        r#"
        struct S(u32);

        impl S {
            fn into_inner(self) -> u32 {
                self.0
            }
        }

        fn main() {
            let s = S(2);
            let c = |x| {
                x + s.into_inner()
            };
            println!("{}", c(1u32));
            println!("{}", c(2u32));
        }
        "#, @r#"
    Error: attempt to use binding `c` without initializing it
        ╭─[ main.rs:15:20 ]
        │
     15 │     println!("{}", c(2u32));
        │                    ┬
        │                    ╰── uninitialized
    ────╯
    "#);
}

#[test]
fn closure_mutates_capture() {
    assert_output(
        r#"
        fn main() {
        let b = 3;
            let a = |x| b += x;
            a(2);
            println!("{}", b);
            a(3);
            println!("{}", b);
        }
        "#,
        "
        5
        8
        ",
    );
}

#[test]
fn closure_in_generic_fn_impl_fn() {
    assert_output(
        r#"
        fn g<F: Fn(u32)>(f: F) {
            let mut i = 0;
            while i < 3 {
                f(i);
                i += 1;
            }
        }

        fn main() {
            g(|v| println!("{}", v));
        }
        "#,
        "
        0
        1
        2
        ",
    );
}

#[test]
fn closure_in_generic_fn_impl_fn_mut() {
    assert_output(
        r#"
        fn g<F: FnMut(u32)>(f: F) {
            let mut i = 0;
            while i < 3 {
                f(i);
                i += 1;
            }
        }

        fn main() {
            let mut x = 5;
            g(|v| {
                x += 1;
                println!("{}", v);
                println!("{}", x);
            });
        }
        "#,
        "
        0
        6
        1
        7
        2
        8
        ",
    );
}
