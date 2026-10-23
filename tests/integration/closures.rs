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

#[test]
fn closure_in_generic_fn_impl_fn_once() {
    assert_output(
        r#"
        fn g<F: FnOnce(u32)>(f: F) {
            f(1);
        }

        struct S(u32);

        fn main() {
            let x = S(5);
            g(|v| {
                println!("{}", v);
                println!("{}", x.0);
                drop(x);
            });
        }
        "#,
        "
        1
        5
        ",
    );
}

#[test]
fn fn_bound_doesnt_accept_fn_mut() {
    assert_error!(
        r#"
        fn g<F: Fn(u32)>(f: F) {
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
        @"
    Error: the trait bound `ClosureStruct(crate::main::Closure(0)): core::ops::function::Fn<(u32,)>` is not satisfied
        ╭─[ main.rs:11:5 ]
        │
     11 │     g(|v| {
        │     ┬
        │     ╰── unsatisfied trait bound
        │
        ├─[ main.rs:11:5 ]
        │
      1 │ fn g<F: Fn(u32)>(f: F) {
        │         ───┬───
        │            ╰───── trait bound introduced here
        │
     11 │     g(|v| {
        │     ┬
        │     ╰── trait `core::ops::function::Fn<(u32,)>` is not implemented for closure struct `crate::main::Closure(0)`
    ────╯
    "
    );
}

#[test]
fn fn_bound_doesnt_accept_fn_once() {
    assert_error!(
        r#"
        fn g<F: Fn(u32)>(f: F) {
            let mut i = 0;
            while i < 3 {
                f(i);
                i += 1;
            }
        }

        struct S(u32);

        fn main() {
            let mut x = S(5);
            g(|v| {
                println!("{}", v);
                println!("{}", x.0);
                drop(x);
            });
        }
        "#,
        @"
    Error: the trait bound `ClosureStruct(crate::main::Closure(0)): core::ops::function::Fn<(u32,)>` is not satisfied
        ╭─[ main.rs:13:5 ]
        │
     13 │     g(|v| {
        │     ┬
        │     ╰── unsatisfied trait bound
        │
        ├─[ main.rs:13:5 ]
        │
      1 │ fn g<F: Fn(u32)>(f: F) {
        │         ───┬───
        │            ╰───── trait bound introduced here
        │
     13 │     g(|v| {
        │     ┬
        │     ╰── trait `core::ops::function::Fn<(u32,)>` is not implemented for closure struct `crate::main::Closure(0)`
    ────╯
    "
    );
}

#[test]
fn fn_mut_bound_doesnt_accept_fn_once() {
    assert_error!(
        r#"
        fn g<F: FnMut(u32)>(f: F) {
            let mut i = 0;
            while i < 3 {
                f(i);
                i += 1;
            }
        }

        struct S(u32);

        fn main() {
            let mut x = S(5);
            g(|v| {
                println!("{}", v);
                println!("{}", x.0);
                drop(x);
            });
        }
        "#,
        @"
    Error: the trait bound `ClosureStruct(crate::main::Closure(0)): core::ops::function::FnMut<(u32,)>` is not satisfied
        ╭─[ main.rs:13:5 ]
        │
     13 │     g(|v| {
        │     ┬
        │     ╰── unsatisfied trait bound
        │
        ├─[ main.rs:13:5 ]
        │
      1 │ fn g<F: FnMut(u32)>(f: F) {
        │         ─────┬────
        │              ╰────── trait bound introduced here
        │
     13 │     g(|v| {
        │     ┬
        │     ╰── trait `core::ops::function::FnMut<(u32,)>` is not implemented for closure struct `crate::main::Closure(0)`
    ────╯
    "
    );
}
