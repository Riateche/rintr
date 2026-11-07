use crate::{
    assert_error,
    runner::{assert_output, try_execute_common},
};

#[test]
fn if_expression() {
    assert_output(
        r#"
        fn main() {
            let a = true;
            let r = if a {
                1
            } else {
                2
            };
            println_old!("{}", r);
        }
        "#,
        "1",
    );
}

#[test]
fn if_expression2() {
    assert_output(
        r#"
        fn main() {
            let a = false;
            let r = if a {
                1
            } else {
                2
            };
            println_old!("{}", r);
        }
        "#,
        "2",
    );
}

#[test]
fn if_expression_condition_type_mismatch() {
    assert_error!(
        r#"
        fn main() {
            let a = 2;
            let r = if a {
                1
            } else {
                2
            };
            println_old!("{}", r);
        }
        "#,
        @"
    Error: type mismatch: expected `bool`, provided `i32`
       ╭─[ main.rs:3:16 ]
       │
     3 │     let r = if a {
       │                ┬
       │                ╰── type mismatch
    ───╯
    ");
}

#[test]
fn if_expression_disallows_non_unit_value_without_else() {
    assert_error!(
        r#"
        fn main() {
            let a = true;
            let r = if a {
                1
            };
            println_old!("{}", r);
        }
        "#,
        @"
    Error: type mismatch: expected `()`, provided `i32`
       ╭─[ main.rs:4:9 ]
       │
     4 │         1
       │         ┬
       │         ╰── type mismatch
    ───╯
    ");
}

#[test]
fn if_else_if_else() {
    assert_output(
        r#"
        fn main() {
            let a = false;
            let b = false;
            let r = if a {
                1
            } else if b {
                2
            } else {
                3
            };
            println_old!("{}", r);
        }
        "#,
        "3",
    );
}

const OVERFLOW_ADD: &str = r#"
    fn main() {
        let a = 0xFFFFFFFF_u32;
        let b = 1_u32;
        let c = a + b;
        println_old!("{}", c);
    }
    "#;

const OVERFLOW_SUB: &str = r#"
    fn main() {
        let a = 0_u32;
        let b = 1_u32;
        let c = a - b;
        println_old!("{}", c);
    }
    "#;

const OVERFLOW_ADD_ASSIGN: &str = r#"
    fn main() {
        let mut a = 0xFFFFFFFF_u32;
        let b = 1_u32;
        a += b;
        println_old!("{}", a);
    }
    "#;

const OVERFLOW_SUB_ASSIGN: &str = r#"
    fn main() {
        let mut a = 0_u32;
        let b = 1_u32;
        a -= b;
        println_old!("{}", a);
    }
    "#;

/// A shift amount whose type differs from the value's, to exercise a `Shl<u8>` override
/// rather than the `Shl<Self>` and `Shl<i32>` ones the other tests reach.
const OVERFLOW_SHL: &str = r#"
    fn main() {
        let a = 1_u32;
        let b = 32_u8;
        println_old!("{}", a << b);
    }
    "#;

fn run_with_overflow_checks(code: &str, enabled: bool) -> String {
    try_execute_common("main.rs", code, enabled, false, true).unwrap()
}

#[test]
#[should_panic(expected = "attempt to add with overflow")]
fn addition_with_overflow_checks() {
    run_with_overflow_checks(OVERFLOW_ADD, true);
}

#[test]
fn addition_without_overflow_checks() {
    let stdout = run_with_overflow_checks(OVERFLOW_ADD, false);
    assert_eq!(stdout, "0\n");
}

#[test]
#[should_panic(expected = "attempt to subtract with overflow")]
fn subtraction_with_overflow_checks() {
    run_with_overflow_checks(OVERFLOW_SUB, true);
}

#[test]
fn subtraction_without_overflow_checks() {
    let stdout = run_with_overflow_checks(OVERFLOW_SUB, false);
    assert_eq!(stdout, "4294967295\n"); // 2^32 - 1
}

#[test]
#[should_panic(expected = "attempt to shift left with overflow")]
fn shift_with_overflow_checks() {
    run_with_overflow_checks(OVERFLOW_SHL, true);
}

#[test]
fn shift_without_overflow_checks() {
    let stdout = run_with_overflow_checks(OVERFLOW_SHL, false);
    assert_eq!(stdout, "1\n"); // The amount is taken modulo 32.
}

#[test]
fn const_in_module() {
    assert_output(
        r#"
        const A: u32 = 1;
        fn main() {
            println_old!("{}", A);
        }
        "#,
        "1",
    );
}

#[test]
fn const_assertions() {
    assert_output(
        r#"
        const _: () = assert!(1 == 1);

        const _: () = assert!(2 == 2);

        fn main() {
            println_old!("{}", 1);
        }
        "#,
        "1",
    );
}

#[test]
fn const_assertion_fails() {
    assert_error!(
        r#"
        const A: () = assert!(1 == 2);
        fn main() {
            A;
        }
        "#,
        @"
    Error: assertion failed
       ╭─[ main.rs:1:23 ]
       │
     1 │ const A: () = assert!(1 == 2);
       │                       ───┬──
       │                          ╰──── this is false
    ───╯
    "
    );
}

#[test]
fn unnamed_const_forbidden_in_impl() {
    assert_error!(
        r#"
        struct S;
        impl S {
            const _: () = assert!(2 == 2);
        }

        fn main() {
        }
        "#,
        @"
    Error: `const` items in this context need a name
       ╭─[ main.rs:3:11 ]
       │
     3 │     const _: () = assert!(2 == 2);
       │           ┬
       │           ╰── `_` is not a valid name for this `const` item
    ───╯
    ");
}

#[test]
fn const_assertions_not_evaluated_in_impl() {
    assert_output(
        r#"
        struct S;
        impl S {
            const A: () = assert!(1 == 2);
        }

        fn main() {
            println_old!("{}", 1);
        }
        "#,
        "1",
    );
}

#[test]
fn dereference_of_non_reference() {
    assert_error!(
        r#"
        fn main() {
            let x = 1;
            let _y = *x;
        }
        "#,
        @"
    Error: primitive type `i32` cannot be dereferenced
       ╭─[ main.rs:3:14 ]
       │
     3 │     let _y = *x;
       │              ─┬
       │               ╰── not a reference
    ───╯
    "
    );
}

#[test]
fn shared_reference_where_mutable_expected() {
    assert_error!(
        r#"
        fn f(x: &mut u32) {}
        fn main() {
            let a = 1_u32;
            f(&a);
        }
        "#,
        @"
    Error: type mismatch: expected `&mut u32`, provided `&u32`
       ╭─[ main.rs:4:7 ]
       │
     4 │     f(&a);
       │       ─┬
       │        ╰── type mismatch
    ───╯
    "
    );
}

/// The other direction is a coercion: a `&mut` is accepted where a `&` is expected.
#[test]
fn mutable_reference_where_shared_expected() {
    assert_output(
        r#"
        fn f(x: &u32) -> u32 {
            *x
        }
        fn main() {
            let mut a = 1_u32;
            println_old!("{}", f(&mut a));
        }
        "#,
        "1",
    );
}

// A branch that diverges has type `!`, which must unify with whatever the other branch
// produces rather than forcing the `let` to be `()`.
#[test]
fn diverging_if_branch_unifies_with_the_other() {
    assert_output(
        r#"
        fn f(c: bool) -> u32 {
            let x = if c {
                1_u32
            } else {
                return 0;
            };
            x
        }
        fn main() {
            println_old!("{}", f(true));
            println_old!("{}", f(false));
        }
        "#,
        "
        1
        0
        ",
    );
}

#[test]
fn diverging_loop_body_unifies_with_break_value() {
    assert_output(
        r#"
        fn f(c: bool) -> u32 {
            let x = loop {
                if c {
                    break 1_u32;
                } else {
                    return 9;
                }
            };
            x
        }
        fn main() {
            println_old!("{}", f(true));
            println_old!("{}", f(false));
        }
        "#,
        "
        1
        9
        ",
    );
}

#[test]
fn read_of_uninitialized_binding() {
    assert_error!(
        r#"
        fn main() {
            let x: u32;
            println_old!("{}", x);
        }
        "#,
        @r#"
    Error: attempt to use binding `x` without initializing it
       ╭─[ main.rs:3:24 ]
       │
     3 │     println_old!("{}", x);
       │                        ┬
       │                        ╰── uninitialized
    ───╯
    "#
    );
}

/// A zero-sized value has no bytes to mark uninitialized, and a `Copy` one is never moved out
/// of, so neither the memory nor the move machinery would notice. Its initialization flag is
/// what does -- which is why every local gets one, `Copy` or not.
#[test]
fn read_of_uninitialized_zero_sized_copy_binding() {
    assert_error!(
        r#"
        fn take(unit: ()) {}

        fn main() {
            let u: ();
            take(u);
        }
        "#,
        @"
    Error: attempt to use binding `u` without initializing it
       ╭─[ main.rs:5:10 ]
       │
     5 │     take(u);
       │          ┬
       │          ╰── uninitialized
    ───╯
    "
    );
}

#[test]
fn read_of_conditionally_initialized_binding() {
    assert_error!(
        r#"
        fn main() {
            let x: u32;
            if false {
                x = 1;
            }
            println_old!("{}", x);
        }
        "#,
        @r#"
    Error: attempt to use binding `x` without initializing it
       ╭─[ main.rs:6:24 ]
       │
     6 │     println_old!("{}", x);
       │                        ┬
       │                        ╰── uninitialized
    ───╯
    "#
    );
}

#[test]
fn binding_with_no_type_constraint() {
    assert_error!(
        r#"
        fn f<T>(x: T) {}
        fn main() {
            let x;
            f(x);
        }
        "#,
        @"
    Error: cannot infer type of this expression
       ╭─[ main.rs:3:9 ]
       │
     3 │     let x;
       │         ┬
       │         ╰── unknown type
    ───╯
    "
    );
}

// `+=` dispatches to a different `core` impl than `+`, so it needs its own override and
// its own proof that the override honours `overflow_checks`.

#[test]
#[should_panic(expected = "attempt to add with overflow")]
fn add_assign_with_overflow_checks() {
    run_with_overflow_checks(OVERFLOW_ADD_ASSIGN, true);
}

#[test]
fn add_assign_without_overflow_checks() {
    let stdout = run_with_overflow_checks(OVERFLOW_ADD_ASSIGN, false);
    assert_eq!(stdout, "0\n");
}

#[test]
#[should_panic(expected = "attempt to subtract with overflow")]
fn sub_assign_with_overflow_checks() {
    run_with_overflow_checks(OVERFLOW_SUB_ASSIGN, true);
}

#[test]
fn sub_assign_without_overflow_checks() {
    let stdout = run_with_overflow_checks(OVERFLOW_SUB_ASSIGN, false);
    assert_eq!(stdout, "4294967295\n"); // 2^32 - 1
}
