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
        "#,
        rustc: "borrow of moved value: `s`",
        @r#"
    Error: attempt to use `s.0` without initializing it
        ╭─[ main.rs:15:5 ]
        │
     15 │     println!("{}", s.0);
        │     ───┬───
        │        ╰───── uninitialized
    ────╯
    "#
    );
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
        "#,
        rustc: "use of moved value: `c`",
        @r#"
    Error: attempt to use binding `c` without initializing it
        ╭─[ main.rs:15:20 ]
        │
     15 │     println!("{}", c(2u32));
        │                    ┬
        │                    ╰── uninitialized
    ────╯
    "#
    );
}

#[test]
fn closure_mutates_capture() {
    assert_output(
        r#"
        fn main() {
            let mut b = 3;
            let mut a = |x| b += x;
            a(2);
            a(3);
            println!("{}", b);
        }
        "#,
        "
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
        fn g<F: FnMut(u32)>(mut f: F) {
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
        rustc: "cannot assign to `x`, as it is a captured variable in a `Fn` closure",
        @"
    Error: expected a closure that implements the `Fn` trait, but this closure only implements `FnMut`
        ╭─[ main.rs:11:7 ]
        │
     11 │     g(|v| {
        │       ─┬─
        │        ╰─── this closure implements `FnMut`, not `Fn`
     12 │         x += 1;
        │         ┬
        │         ╰── closure is `FnMut` because it mutates the variable `x` here
        │
        ├─[ main.rs:11:7 ]
        │
      1 │ fn g<F: Fn(u32)>(f: F) {
        │         ───┬───
        │            ╰───── required by this bound in function `g`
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
        rustc: "cannot move out of `x`, a captured variable in an `Fn` closure",
        @"
    Error: expected a closure that implements the `Fn` trait, but this closure only implements `FnOnce`
        ╭─[ main.rs:13:7 ]
        │
     13 │     g(|v| {
        │       ─┬─
        │        ╰─── this closure implements `FnOnce`, not `Fn`
        │
     16 │         drop(x);
        │              ┬
        │              ╰── closure is `FnOnce` because it moves the variable `x` here
        │
        ├─[ main.rs:13:7 ]
        │
      1 │ fn g<F: Fn(u32)>(f: F) {
        │         ───┬───
        │            ╰───── required by this bound in function `g`
    ────╯
    "
    );
}

#[test]
fn fn_mut_bound_doesnt_accept_fn_once() {
    assert_error!(
        r#"
        fn g<F: FnMut(u32)>(mut f: F) {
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
        rustc: "cannot move out of `x`, a captured variable in an `FnMut` closure",
        @"
    Error: expected a closure that implements the `FnMut` trait, but this closure only implements `FnOnce`
        ╭─[ main.rs:13:7 ]
        │
     13 │     g(|v| {
        │       ─┬─
        │        ╰─── this closure implements `FnOnce`, not `FnMut`
        │
     16 │         drop(x);
        │              ┬
        │              ╰── closure is `FnOnce` because it moves the variable `x` here
        │
        ├─[ main.rs:13:7 ]
        │
      1 │ fn g<F: FnMut(u32)>(mut f: F) {
        │         ─────┬────
        │              ╰────── required by this bound in function `g`
    ────╯
    "
    );
}

/// A closure whose body type needs no inference round is desugared in the very first
/// iteration.
#[test]
fn closure_with_suffixed_literal_body() {
    assert_output(
        r#"
        fn main() {
            let a = || 1u32;
            println!("{}", a());
        }
        "#,
        "
        1
        ",
    );
}

#[test]
fn closure_with_fully_known_body_type() {
    assert_output(
        r#"
        struct S {
            v: u32,
        }

        fn f() -> u32 {
            7
        }

        fn main() {
            let flag = || true;
            let call = || f();
            let struct_ = || S { v: 9 };
            println!("{}", flag());
            println!("{}", call());
            println!("{}", struct_().v);
        }
        "#,
        "
        true
        7
        9
        ",
    );
}

/// The closure's own body carries a call to another closure, so the rewrite has to happen before the body is
/// moved into the cache -- nothing walks it afterwards.
#[test]
fn closure_calls_captured_closure() {
    assert_output(
        r#"
        fn main() {
            let a = || 1u32;
            let b = || a() + 1;
            println!("{}", b());
        }
        "#,
        "
        2
        ",
    );
}

#[test]
fn nested_closure() {
    assert_output(
        r#"
        fn main() {
            let a = || {
                let b = || 2u32;
                b() + 1
            };
            println!("{}", a());
        }
        "#,
        "
        3
        ",
    );
}

/// A nested closure that captures a local of the enclosing closure rather than of the
/// function, so the inner capture is rewritten twice: once into the inner closure's field,
/// then as part of the outer body.
#[test]
fn nested_closure_captures_outer_closure_local() {
    assert_output(
        r#"
        fn main() {
            let k = 10u32;
            let a = || {
                let t = k + 1;
                let b = || t * 2;
                b()
            };
            println!("{}", a());
        }
        "#,
        "
        22
        ",
    );
}

#[test]
fn closure_in_method_captures_self() {
    assert_output(
        r#"
        struct S {
            n: u32,
        }

        impl S {
            fn go(&self) -> u32 {
                let c = || self.n + 1;
                c()
            }
        }

        fn main() {
            let s = S { n: 3 };
            println!("{}", s.go());
        }
        "#,
        "
        4
        ",
    );
}

#[test]
fn fn_item_declared_in_closure_body() {
    assert_output(
        r#"
        fn main() {
            let a = || {
                fn inner() -> u32 {
                    9
                }
                inner()
            };
            println!("{}", a());
        }
        "#,
        "
        9
        ",
    );
}

/// The outer closure's body is itself a closure, so its return type is the inner capture struct.
#[test]
fn closure_returning_closure() {
    assert_output(
        r#"
        fn main() {
            let a = || || 7u32;
            println!("{}", a()());
        }
        "#,
        "
        7
        ",
    );
}

/// Dereferencing a captured reference is a read of the reference, so the closure stays `Fn`.
#[test]
fn closure_reads_through_captured_reference() {
    assert_output(
        r#"
        fn main() {
            let v = 5u32;
            let r = &v;
            let f = || *r;
            println!("{}", f());
            println!("{}", f());
        }
        "#,
        "
        5
        5
        ",
    );
}

/// An assignment through an index captures the indexed local mutably *and* the index as a
/// read.
#[test]
fn closure_assigns_through_captured_index() {
    assert_output(
        r#"
        fn main() {
            let mut v = [0u32, 0, 0];
            let i = 2usize;
            let mut f = || v[i] = 9;
            f();
            println!("{}", v[2]);
            println!("{}", v[0]);
        }
        "#,
        "
        9
        0
        ",
    );
}

#[test]
fn closure_captures_struct_update_base() {
    assert_output(
        r#"
        struct S {
            a: u32,
            b: u32,
        }

        fn main() {
            let base = S { a: 1, b: 2 };
            let n = 5u32;
            let f = || S { a: n, ..base };
            let r = f();
            println!("{}", r.a);
            println!("{}", r.b);
        }
        "#,
        "
        5
        2
        ",
    );
}

#[test]
fn closure_captures_in_let_else_diverge() {
    assert_output(
        r#"
        fn main() {
            let o: Option<u32> = None;
            let k = 10u32;
            let f = || {
                let mut total = 0u32;
                loop {
                    let Some(x) = o else {
                        total = k;
                        break;
                    };
                    total += x;
                    break;
                }
                total
            };
            println!("{}", f());
        }
        "#,
        "
        10
        ",
    );
}

/// A field read of a captured struct holds it by reference when the field is `Copy`, so the
/// struct is still usable afterwards.
#[test]
fn closure_captures_field_by_ref() {
    assert_output(
        r#"
        struct S {
            n: u32,
        }

        fn main() {
            let s = S { n: 4 };
            let f = || s.n + 1;
            println!("{}", f());
            println!("{}", f());
            println!("{}", s.n);
        }
        "#,
        "
        5
        5
        4
        ",
    );
}

/// A `return` in a closure body leaves the closure, not the function around it.
#[test]
fn closure_returns_from_itself() {
    assert_output(
        r#"
        fn main() {
            let f = || {
                return 3u32;
            };
            println!("{}", f());
        }
        "#,
        "
        3
        ",
    );
}

/// The closure's return type is inferred from the `return` even though the body diverges, and
/// the tail expression agrees with it.
#[test]
fn closure_returns_early() {
    assert_output(
        r#"
        fn main() {
            let x = 1u32;
            let f = || {
                if x > 0 {
                    return 3u32;
                }
                4u32
            };
            println!("{}", f());
        }
        "#,
        "
        3
        ",
    );
}

/// A declared return type is what the `return` is checked against, and the enclosing function
/// returning something else makes no difference.
#[test]
fn closure_returns_with_declared_type() {
    assert_output(
        r#"
        fn g() -> u32 {
            let f = || -> u32 { return 3 };
            f()
        }

        fn main() {
            println!("{}", g());
        }
        "#,
        "
        3
        ",
    );
}

/// A capture-free closure is `Copy`, so passing it to a bound twice is not a double move.
#[test]
fn capture_free_closure_is_copy() {
    assert_output(
        r#"
        fn g<F: Fn(u32)>(f: F) {
            f(1);
        }

        fn main() {
            let a = |x| println!("{}", x);
            g(a);
            g(a);
        }
        "#,
        "
        1
        1
        ",
    );
}

/// A closure holding only shared references to `Copy` locals is `Copy` too.
#[test]
fn closure_with_copy_captures_is_copy() {
    assert_output(
        r#"
        fn main() {
            let k = 5u32;
            let a = || k + 1;
            let b = a;
            println!("{}", a());
            println!("{}", b());
        }
        "#,
        "
        6
        6
        ",
    );
}

/// The other side of [`closure_with_copy_captures_is_copy`]: a capture held by mutable
/// reference is not `Copy`, so the closure is not `Copy` either.
#[test]
fn closure_with_mutable_capture_is_not_copy() {
    assert_error!(
        r#"
        fn g<F: FnMut(u32)>(mut f: F) {
            f(1);
        }

        fn main() {
            let mut k = 0u32;
            let a = |v| k += v;
            g(a);
            g(a);
        }
        "#,
        rustc: "use of moved value: `a`",
        @"
    Error: attempt to use binding `a` without initializing it
       ╭─[ main.rs:9:7 ]
       │
     9 │     g(a);
       │       ┬
       │       ╰── uninitialized
    ───╯
    "
    );
}

/// `break` cannot leave a closure, so the loop around the closure is not a target for it --
/// and neither is a labeled one.
#[test]
fn break_inside_closure() {
    assert_error!(
        r#"
        fn main() {
            let mut i = 0u32;
            while i < 3 {
                let f = || {
                    break;
                };
                f();
                i += 1;
            }
        }
        "#,
        rustc: "`break` inside of a closure",
        @"
    Error: `break` in a closure cannot refer to a loop or block outside of the closure
       ╭─[ main.rs:5:13 ]
       │
     5 │             break;
       │             ──┬──
       │               ╰──── `break` cannot escape the closure
    ───╯
    "
    );
}

#[test]
fn break_with_label_inside_closure() {
    assert_error!(
        r#"
        fn main() {
            'a: loop {
                let f = || {
                    break 'a;
                };
                f();
            }
        }
        "#,
        rustc: "`break` inside of a closure",
        @"
    Error: `break` in a closure cannot refer to a loop or block outside of the closure
       ╭─[ main.rs:4:13 ]
       │
     4 │             break 'a;
       │             ────┬───
       │                 ╰───── `break` cannot escape the closure
    ───╯
    "
    );
}

#[test]
fn continue_inside_closure() {
    assert_error!(
        r#"
        fn main() {
            let mut i = 0u32;
            'a: while i < 3 {
                let f = || {
                    continue 'a;
                };
                f();
                i += 1;
            }
        }
        "#,
        rustc: "`continue` inside of a closure",
        @"
    Error: `continue` in a closure cannot refer to a loop or block outside of the closure
       ╭─[ main.rs:5:13 ]
       │
     5 │             continue 'a;
       │             ─────┬─────
       │                  ╰─────── `continue` cannot escape the closure
    ───╯
    "
    );
}

/// Reported even though the closure is never called: a closure body is analysed with the
/// function that contains it, so this does not wait for the body to be lowered.
#[test]
fn break_inside_uncalled_closure() {
    assert_error!(
        r#"
        fn main() {
            let v = loop {
                let f = || {
                    break 5u32;
                };
                break true;
            };
            println!("{}", v);
        }
        "#,
        rustc: "`break` inside of a closure",
        @"
    Error: `break` in a closure cannot refer to a loop or block outside of the closure
       ╭─[ main.rs:4:13 ]
       │
     4 │             break 5u32;
       │             ─────┬────
       │                  ╰────── `break` cannot escape the closure
    ───╯
    "
    );
}

/// A loop written inside the closure is a target like any other.
#[test]
fn break_inside_loop_inside_closure() {
    assert_output(
        r#"
        fn main() {
            let f = || {
                let mut i = 0u32;
                loop {
                    i += 1;
                    if i > 2 {
                        break i;
                    }
                }
            };
            println!("{}", f());
        }
        "#,
        "
        3
        ",
    );
}

/// The receiver inserted when the call is promoted is not one the caller wrote, so it must
/// not be counted: this used to report "expected 1, provided 2".
#[test]
fn closure_called_with_too_many_arguments() {
    assert_error!(
        r#"
        fn main() {
            let a = || 1u32;
            println!("{}", a(5u32));
        }
        "#,
        rustc: "this function takes 0 arguments but 1 argument was supplied",
        @r#"
    Error: invalid number of arguments: expected 0, provided 1
       ╭─[ main.rs:3:20 ]
       │
     3 │     println!("{}", a(5u32));
       │                    ───┬───
       │                       ╰───── invalid number of arguments
    ───╯
    "#
    );
}

/// Same count, through an `Fn` bound rather than a closure of its own.
#[test]
fn fn_bound_called_with_too_many_arguments() {
    assert_error!(
        r#"
        fn g<F: Fn(u32)>(f: F) {
            f(1, 2);
        }

        fn main() {
            g(|x| println!("{}", x));
        }
        "#,
        rustc: "this function takes 1 argument but 2 arguments were supplied",
        @"
    Error: invalid number of arguments: expected 1, provided 2
       ╭─[ main.rs:2:5 ]
       │
     2 │     f(1, 2);
       │     ───┬───
       │        ╰───── invalid number of arguments
    ───╯
    "
    );
}

/// A closure whose body never produces a value returns `!`.
#[test]
fn closure_that_never_returns() {
    assert_output(
        r#"
        fn main() {
            let f = || loop {};
            let _ = &f;
            println!("done");
        }
        "#,
        "
        done
        ",
    );
}

/// Nothing says what the parameter of a closure that is never called is.
#[test]
fn closure_with_uninferable_types() {
    assert_error!(
        r#"
        fn main() {
            let f = |x| x;
            let _ = &f;
        }
        "#,
        rustc: "type annotations needed",
        @"
    Error: type annotations needed: cannot infer the return type of this closure
       ╭─[ main.rs:2:13 ]
       │
     2 │     let f = |x| x;
       │             ──┬──
       │               ╰──── cannot infer type
    ───╯
    "
    );
}

/// A wrong-arity call of a closure with parameters reports the arity, and not that the type
/// of the parameter cannot be inferred.
#[test]
fn closure_with_args_called_with_too_many_arguments() {
    assert_error!(
        r#"
        fn main() {
            let a = |x| x;
            println!("{}", a(1u32, 2u32));
        }
        "#,
        rustc: "this function takes 1 argument but 2 arguments were supplied",
        @r#"
    Error: invalid number of arguments: expected 1, provided 2
       ╭─[ main.rs:3:20 ]
       │
     3 │     println!("{}", a(1u32, 2u32));
       │                    ──────┬──────
       │                          ╰──────── invalid number of arguments
    ───╯
    "#
    );
}

/// A closure parameter carries its own type annotation.
#[test]
fn closure_with_annotated_parameter() {
    assert_output(
        r#"
        fn main() {
            let a = |x: u32| x + 1;
            println!("{}", a(2));
        }
        "#,
        "
        3
        ",
    );
}

#[test]
fn closure_with_annotated_parameters_and_return_type() {
    assert_output(
        r#"
        fn main() {
            let a = |x: u32, y: u32| -> u32 { x + y };
            println!("{}", a(2, 3));
        }
        "#,
        "
        5
        ",
    );
}

/// An annotated parameter needs nothing inferred, so the closure can be held somewhere that
/// never calls it.
#[test]
fn annotated_closure_in_struct_field() {
    assert_output(
        r#"
        struct H<F> {
            f: F,
        }

        fn main() {
            let h = H { f: |x: u32| x * 2 };
            println!("{}", (h.f)(3));
        }
        "#,
        "
        6
        ",
    );
}

/// The annotation and the bound have to agree, and the bound is what the closure is checked
/// against -- see [`closure_in_generic_fn_impl_fn`] for the inferred form.
#[test]
fn annotated_closure_passed_to_fn_bound() {
    assert_output(
        r#"
        fn g<F: Fn(u32)>(f: F) {
            f(1);
        }

        fn main() {
            g(|v: u32| println!("{}", v));
        }
        "#,
        "
        1
        ",
    );
}

/// The annotation fixes the parameter type, so a wrong argument is reported against it.
#[test]
fn annotated_closure_rejects_wrong_argument() {
    assert_error!(
        r#"
        fn main() {
            let a = |x: u32| x;
            println!("{}", a(1u8));
        }
        "#,
        rustc: [
            "mismatched types",
            "expected `u32`, found `u8`",
        ],
        @r#"
    Error: type mismatch: expected `u32`, provided `u8`
       ╭─[ main.rs:3:22 ]
       │
     3 │     println!("{}", a(1u8));
       │                      ─┬─
       │                       ╰─── type mismatch
    ───╯
    "#
    );
}

#[test]
fn closure_with_wildcard_parameter() {
    assert_output(
        r#"
        fn main() {
            let a = |_| 5u32;
            println!("{}", a(1u32));
        }
        "#,
        "
        5
        ",
    );
}

#[test]
fn closure_parameter_patterns() {
    assert_output(
        r#"
        struct Point {
            x: u32,
            y: u32,
        }

        fn call_fn(f: impl Fn((u32, u32)) -> u32) -> u32 {
            f((1, 2))
        }
        fn call_fn_mut(mut f: impl FnMut((u32, u32)) -> u32) -> u32 {
            f((3, 4))
        }
        fn call_fn_once(f: impl FnOnce((u32, u32)) -> u32) -> u32 {
            f((5, 6))
        }

        fn main() {
            let inferred = |(a, b)| a * 10 + b;
            println!("{}", inferred((1u32, 2u32)));

            let ascribed = |(a, b): (u32, u32), _: bool| a + b;
            println!("{}", ascribed((3, 4), true));

            let struct_ = |Point { x, y: mut y2 }: Point| {
                y2 += 1;
                x * 10 + y2
            };
            println!("{}", struct_(Point { x: 5, y: 6 }));

            let offset = 100;
            println!("{}", call_fn(|(a, b)| a + b + offset));
            println!("{}", call_fn_once(|(a, b)| a + b + offset));
            let mut total: u32 = 0;
            println!("{}", call_fn_mut(|(a, b)| {
                total += a + b;
                total
            }));
            println!("{}", call_fn_once(|(a, b)| {
                total += a + b;
                total
            }));
            println!("{}", total);
        }
        "#,
        "
        12
        7
        57
        103
        111
        7
        18
        18
        ",
    );
}

/// A closure argument bound by a pattern is dropped after the bindings of its pattern.
#[test]
fn closure_parameter_pattern_drop_order() {
    assert_output(
        r#"
        struct S(u32);

        impl Drop for S {
            fn drop(&mut self) {
                println!("{}", self.0);
            }
        }

        fn call_fn_once(f: impl FnOnce((S, S), S)) {
            f((S(0), S(1)), S(2))
        }

        fn main() {
            let captured = S(3);
            call_fn_once(move |(x, _), y| {
                let _local = S(4);
                // Naming the whole of `captured`, so that it is what the closure takes: with
                // `captured.0` alone, only that field would be.
                let captured = &captured;
                println!("{}", x.0 * 100 + y.0 * 10 + captured.0);
            });
            println!("{}", 100);
        }
        "#,
        "
        23
        4
        2
        0
        1
        3
        100
        ",
    );
}

/// `Trait(A) -> R` is sugar for the `Fn` family only.
#[test]
fn parenthesized_arguments_on_other_trait() {
    assert_error!(
        r#"
        trait Tr {
            fn m(&self) -> u32;
        }

        struct S;

        impl Tr for S {
            fn m(&self) -> u32 {
                1
            }
        }

        fn g<F: Tr(u32)>(f: F) -> u32 {
            f.m()
        }

        fn main() {
            println!("{}", g(S));
        }
        "#,
        rustc: "parenthetical notation is only stable when used with `Fn`-family traits",
        @"
    Error: unsupported parenthesized arguments for anything but an `Fn` trait
        ╭─[ main.rs:13:9 ]
        │
     13 │ fn g<F: Tr(u32)>(f: F) -> u32 {
        │         ───┬───
        │            ╰───── unsupported
    ────╯
    "
    );
}

/// A closure's capture struct and functions are generic over the parameters of the item the
/// closure is written in, so a capture can be one of them and each call site substitutes its
/// own.
#[test]
fn closure_using_type_parameter_of_enclosing_fn() {
    assert_output(
        r#"
        fn f<T>(t: T) -> T {
            let c = || t;
            c()
        }

        fn main() {
            println!("{}", f(1u32));
        }
        "#,
        "
        1
        ",
    );
}

/// A closure in a generic function that names none of its parameters: the parameter list is
/// still attached, but unused.
#[test]
fn closure_in_generic_fn_without_type_parameters() {
    assert_output(
        r#"
        fn f<T>(t: T) -> u32 {
            let c = || 1u32;
            c() + 1
        }

        fn main() {
            println!("{}", f(5u32));
        }
        "#,
        "
        2
        ",
    );
}

/// One bound per parameter, each matched to its own argument position.
#[test]
fn two_closures_through_separate_bounds() {
    assert_output(
        r#"
        fn g<F: Fn(u32), G: Fn(u32)>(a: F, b: G) {
            a(1);
            b(2);
        }

        fn main() {
            g(|x| println!("{}", x), |y| println!("{}", y + 10));
        }
        "#,
        "
        1
        12
        ",
    );
}

/// The `-> R` of an `Fn(..) -> R` bound constrains `FnOnce::Output`, so the result of calling
/// `F` is a `u32` on its own, with no expected type needed to pin it down.
#[test]
fn fn_bound_return_type_is_usable() {
    assert_output(
        r#"
        fn g<F: Fn(u32) -> u32>(f: F) -> u32 {
            f(1) + f(2)
        }

        fn main() {
            println!("{}", g(|x| x));
        }
        "#,
        "
        3
        ",
    );
}

/// The trait the bound resolved to is what decides whether `Trait(..)` is the `Fn` sugar, not
/// the name written at the use site -- which can be an alias.
#[test]
fn parenthesized_arguments_through_alias() {
    assert_output(
        r#"
        use core::ops::Fn as Fn2;

        fn g<F: Fn2(u32)>(f: F) {
            f(1);
        }

        fn main() {
            g(|x| println!("{}", x));
        }
        "#,
        "
        1
        ",
    );
}

/// The other half of [`parenthesized_arguments_through_alias`]: a trait of the user's own
/// that happens to be called `Fn` is not the `Fn` sugar.
#[test]
fn parenthesized_arguments_on_user_trait_named_fn() {
    assert_error!(
        r#"
        trait Fn {}

        struct S;

        impl Fn for S {}

        fn g<F: Fn(u32)>(f: F) {}

        fn main() {
            g(S);
        }
        "#,
        rustc: "parenthetical notation is only stable when used with `Fn`-family traits",
        @"
    Error: unsupported parenthesized arguments for anything but an `Fn` trait
       ╭─[ main.rs:7:9 ]
       │
     7 │ fn g<F: Fn(u32)>(f: F) {}
       │         ───┬───
       │            ╰───── unsupported
    ───╯
    "
    );
}

/// Each instantiation of the enclosing function gets its own closure: the capture struct is
/// generic over `T`, so `Closure<u32>` and `Closure<bool>` are laid out and called
/// separately. Mirrors [`generic_fn`](super::generics) in shape.
#[test]
fn closure_in_generic_fn_instantiated_twice() {
    assert_output(
        r#"
        fn f<T: Copy + core::fmt::Display>(t: T) {
            let c = || t;
            println!("{}", c());
            println!("{}", c());
        }

        fn main() {
            f(1u32);
            f(true);
        }
        "#,
        "
        1
        1
        true
        true
        ",
    );
}

/// A parameter of the enclosing function in the closure's own signature, not just in a
/// capture.
#[test]
fn closure_with_generic_parameter_in_signature() {
    assert_output(
        r#"
        fn f<T>(t: T) -> T {
            let c = |x: T| x;
            c(t)
        }

        fn main() {
            println!("{}", f(1u32));
            println!("{}", f(7u8));
        }
        "#,
        "
        1
        7
        ",
    );
}

/// The closure's functions carry the enclosing item's `knowns`, so the closure's body can
/// call a method through a bound on `T`.
#[test]
fn closure_uses_bound_of_enclosing_fn() {
    assert_output(
        r#"
        trait Doubled {
            fn doubled(&self) -> u32;
        }

        impl Doubled for u32 {
            fn doubled(&self) -> u32 {
                *self * 2
            }
        }

        fn f<T: Doubled>(t: T) -> u32 {
            let c = || t.doubled();
            c()
        }

        fn main() {
            println!("{}", f(4u32));
        }
        "#,
        "
        8
        ",
    );
}

/// An `impl`'s parameters are in scope too, so a closure in a generic method capturing
/// `self` is generic over them.
#[test]
fn closure_in_generic_impl_method() {
    assert_output(
        r#"
        struct S<T> {
            v: T,
        }

        impl<T: Copy + core::fmt::Display> S<T> {
            fn go(&self) {
                let c = || self.v;
                println!("{}", c());
            }
        }

        fn main() {
            let s = S { v: 3u32 };
            s.go();
            let t = S { v: false };
            t.go();
        }
        "#,
        "
        3
        false
        ",
    );
}

/// Closure can use a const parameter of the outer function.
#[test]
fn closure_uses_const_parameter_of_enclosing_fn() {
    assert_output(
        r#"
        fn f<const N: u32>() -> u32 {
            let c = || N;
            c() + 1
        }

        fn main() {
            println!("{}", f::<5>());
            println!("{}", f::<9>());
        }
        "#,
        "
        6
        10
        ",
    );
}

/// Same shape as [`closure_uses_const_parameter_of_enclosing_fn`]: `T` reaches the body
/// through an associated function rather than through any of the closure's types.
#[test]
fn closure_calls_associated_fn_of_type_parameter() {
    assert_output(
        r#"
        fn f<T: Default + core::fmt::Display>() {
            let c = || {
                let v: T = T::default();
                println!("{}", v);
            };
            c();
        }

        fn main() {
            f::<u32>();
            f::<bool>();
        }
        "#,
        "
        0
        false
        ",
    );
}

/// A closure from a generic function satisfying an `Fn` bound. The bound is checked against
/// the capture struct, whose argument types are declared in terms of the enclosing
/// function's parameters, so the check has to compare the instantiation rather than the
/// generic form.
#[test]
fn closure_from_generic_fn_passed_to_fn_bound() {
    assert_output(
        r#"
        fn apply<A, F: Fn(A)>(a: A, f: F) {
            f(a);
        }

        fn outer<T: Copy + core::fmt::Display>(t: T) {
            apply(t, |x: T| println!("{}", x));
        }

        fn main() {
            outer(5u32);
            outer(true);
        }
        "#,
        "
        5
        true
        ",
    );
}

/// `Copy`-ness of a generic closure is a question about the instantiation: the capture is a
/// `T` moved in, and `u32` is `Copy`, so the closure is too and survives being copied.
#[test]
fn generic_closure_is_copy_when_its_captures_are() {
    assert_output(
        r#"
        fn f<T: Copy + core::fmt::Display>(t: T) {
            let c = move || t;
            let d = c;
            println!("{}", c());
            println!("{}", d());
        }

        fn main() {
            f(5u32);
        }
        "#,
        "
        5
        5
        ",
    );
}

/// The closure's return type is one of the enclosing function's parameters, so the
/// `FnOnce::Output` the bound's caller sees has to be the instantiated one.
#[test]
fn generic_closure_return_type_through_fn_bound() {
    assert_output(
        r#"
        fn g<A, F: Fn() -> A>(f: F) -> A {
            f()
        }

        fn outer<T: Copy + core::fmt::Display>(t: T) -> T {
            g(|| t)
        }

        fn main() {
            println!("{}", outer(5u32));
            println!("{}", outer(false));
        }
        "#,
        "
        5
        false
        ",
    );
}

#[test]
fn fn_bound_return_type_mismatch() {
    assert_error!(
        r#"
        fn g<F: Fn(u32) -> u32>(f: F) -> u32 {
            f(1)
        }

        fn main() {
            println!("{}", g(|_x| true));
        }
        "#,
        rustc: [
            "mismatched types",
            "expected `u32`, found `bool`",
        ],
        @r#"
    Error: type mismatch: expected `u32`, provided `bool`
       ╭─[ main.rs:6:27 ]
       │
     6 │     println!("{}", g(|_x| true));
       │                           ──┬─
       │                             ╰─── type mismatch
    ───╯
    "#
    );
}

/// A bound written without an arrow is not silent about the return type: `Fn(u32)` is
/// `Output = ()`, so a closure that returns another type does not satisfy it.
#[test]
fn fn_bound_without_return_type_rejects_non_unit() {
    assert_error!(
        r#"
        fn g<F: Fn(u32)>(f: F) {
            f(1);
        }

        fn main() {
            g(|_x| 1u32);
        }
        "#,
        rustc: [
            "mismatched types",
            "expected `()`, found `u32`",
        ],
        @"
    Error: type mismatch: expected `()`, provided `u32`
       ╭─[ main.rs:6:12 ]
       │
     6 │     g(|_x| 1u32);
       │            ──┬─
       │              ╰─── type mismatch
    ───╯
    "
    );
}

/// `Fn(..)` spelled through angle brackets does not constrain `Output`.
#[test]
fn angle_bracket_fn_bound_constrains_no_output() {
    assert_output(
        r#"
        #![feature(unboxed_closures)]

        fn g<F: Fn<(u32,)>>(f: F) {
            f(1);
        }

        fn main() {
            g(|x| println!("{}", x));
        }
        "#,
        "
        1
        ",
    );
}

/// A trait method passed as a function pointer takes its `Self` from the `Fn` bound of the
/// parameter it is passed to, and calling it goes through the compiler-generated impl of
/// that bound's trait for function pointers.
#[test]
fn trait_method_as_fn_pointer_through_fn_bound() {
    assert_output(
        r#"
        fn apply<F: FnOnce(&u32) -> u32>(f: F, value: &u32) -> u32 {
            f(value)
        }

        fn main() {
            let value = 21;
            println!("{}", apply(core::clone::Clone::clone, &value));
        }
        "#,
        "21",
    );
}

/// A function pointer implements every `Fn` trait, and the pointer it holds is what the
/// call goes to -- two functions with one signature share the redirect, not the target.
#[test]
fn fn_pointer_through_fn_bounds() {
    assert_output(
        r#"
        fn apply<F: Fn(u32) -> u32>(f: F, v: u32) -> u32 {
            f(v) + f(v)
        }

        fn apply_mut<F: FnMut(u32) -> u32>(mut f: F, v: u32) -> u32 {
            f(v)
        }

        fn apply_once<F: FnOnce(u32) -> u32>(f: F, v: u32) -> u32 {
            f(v)
        }

        fn inc(x: u32) -> u32 {
            x + 1
        }

        fn dec(x: u32) -> u32 {
            x - 1
        }

        fn main() {
            println!("{}", apply(inc, 1));
            println!("{}", apply_mut(inc, 2));
            println!("{}", apply_once(inc, 3));
            println!("{}", apply(dec, 10));
        }
        "#,
        "
        4
        3
        4
        18
        ",
    );
}

/// The closure is checked after the other arguments: the `5u8` is what says that `x` is a
/// `u8`, which has to be known for the method call in the closure.
#[test]
fn closure_parameter_type_from_later_argument() {
    assert_output(
        r#"
        fn apply<T, F: Fn(T) -> T>(f: F, x: T) -> T {
            f(x)
        }

        fn main() {
            println!("{}", apply(|x| x.wrapping_add(1), 5u8));
        }
        "#,
        "
        6
        ",
    );
}

/// A closure captures what the closures in it capture: by mutable reference, by a
/// reference to a field that is only read, and by value.
#[test]
fn closure_captures_what_nested_closure_captures() {
    assert_output(
        r#"
        struct S(u32);

        fn main() {
            let mut n = 0u32;
            let mut outer = || {
                let mut inner = || n += 1;
                inner();
                inner();
            };
            outer();
            println!("{}", n);

            let s = S(7);
            let f = || {
                let g = move || s.0 + 1;
                g()
            };
            println!("{}", f());

            let t = S(3);
            let h = || {
                let k = || t;
                k().0
            };
            println!("{}", h());
        }
        "#,
        "
        2
        8
        3
        ",
    );
}

/// A branch that never produces a value says nothing about what the closure returns.
#[test]
fn closure_with_diverging_branch() {
    assert_output(
        r#"
        fn main() {
            let f = |x: Option<u32>| match x {
                Some(v) => v,
                None => loop {},
            };
            println!("{}", f(Some(3)));
            let g = |x: u32| {
                if x > 2 {
                    return 7;
                }
                x
            };
            println!("{} {}", g(1), g(5));
        }
        "#,
        "
        3
        1 7
        ",
    );
}

/// The bound of the method says what the closure is called with, and the type of the
/// adapter that holds the closure is a receiver like any other.
#[test]
fn closures_in_iterator_chain() {
    assert_output(
        r#"
        fn main() {
            let v = [1u32, 2, 3];
            println!("{:?}", v.iter().map(|x| x * 2).next());
            let mut total = 0;
            v.iter().for_each(|x| total += *x);
            println!("{}", total);
            println!("{:?}", v.iter().position(|x| *x == 2));
        }
        "#,
        "
        Some(2)
        6
        Some(1)
        ",
    );
}

/// The type of a closure parameter has to be known where a method is called on it. A call
/// of the closure further down does not help.
#[test]
fn method_call_on_closure_parameter_of_unknown_type() {
    assert_error!(
        r#"
        fn main() {
            let f = |x| x.len();
            println!("{}", f("abc"));
        }
        "#,
        rustc: "type annotations needed",
        @"
    Error: type annotations needed: the type must be known for a method call
       ╭─[ main.rs:2:17 ]
       │
     2 │     let f = |x| x.len();
       │              ┬  ┬
       │              │  ╰── cannot infer type
       │              │
       │              ╰───── the type of `x` is not known
    ───╯
    "
    );
}

#[test]
fn closure_with_wrong_parameter_count_for_bound() {
    assert_error!(
        r#"
        fn g<F: Fn(u32, u32)>(f: F) {
            f(1, 2)
        }

        fn main() {
            g(|x| println!("{}", x));
        }
        "#,
        rustc: "closure is expected to take 2 arguments, but it takes 1 argument",
        @r#"
    Error: closure is expected to take 2 arguments, but it takes 1 argument
       ╭─[ main.rs:6:7 ]
       │
     6 │     g(|x| println!("{}", x));
       │       ─┬─
       │        ╰─── invalid number of arguments
       │
       ├─[ main.rs:6:7 ]
       │
     1 │ fn g<F: Fn(u32, u32)>(f: F) {
       │         ──────┬─────
       │               ╰─────── required by this bound in function `g`
    ───╯
    "#
    );
}

#[test]
fn closure_with_wrong_parameter_type_for_bound() {
    assert_error!(
        r#"
        fn g<F: Fn(u32) -> u32>(f: F) -> u32 {
            f(1)
        }

        fn main() {
            println!("{}", g(|x: u8| 1u32));
        }
        "#,
        rustc: "type mismatch in closure arguments",
        @r#"
    Error: type mismatch in closure arguments: expected `|u32|`, found `|u8|`
       ╭─[ main.rs:6:22 ]
       │
     6 │     println!("{}", g(|x: u8| 1u32));
       │                      ───┬───
       │                         ╰───── type mismatch
       │
       ├─[ main.rs:6:22 ]
       │
     1 │ fn g<F: Fn(u32) -> u32>(f: F) -> u32 {
       │         ───────┬──────
       │                ╰──────── required by this bound in function `g`
    ───╯
    "#
    );
}
