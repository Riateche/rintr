use crate::{assert_error, runner::assert_output};

#[test]
fn function_call() {
    assert_output(
        r#"
        fn alu(a: u32, b: u32, sel: bool) -> u32 {
            if sel { a + b } else { a - b }
        }

        fn main() {
            println!("{}", alu(10, 5, true));
            println!("{}", alu(10, 5, false));
        }
        "#,
        "
        15
        5
        ",
    );
}

#[test]
fn expected_function() {
    assert_error!(
        r#"
        fn main() {
            let foo = 42;
            println!("{}", foo(10));
        }
        "#,
        rustc: "expected function, found `{integer}`",
        @r#"
    Error: expected function, found {integer}
       ╭─[ main.rs:3:20 ]
       │
     3 │     println!("{}", foo(10));
       │                    ─┬─
       │                     ╰─── not a function
    ───╯
    "#
    );
}

#[test]
fn incorrect_number_of_function_parameters() {
    assert_error!(
        r#"
        fn foo(a: u32, b: u32) -> u32 {
            a + b
        }

        fn main() {
            println!("{}", foo(10));
        }
        "#,
        rustc: "this function takes 2 arguments but 1 argument was supplied",
        @r#"
    Error: invalid number of arguments: expected 2, provided 1
       ╭─[ main.rs:6:20 ]
       │
     6 │     println!("{}", foo(10));
       │                    ───┬───
       │                       ╰───── invalid number of arguments
    ───╯
    "#
    );
}

#[test]
fn incorrect_return_type_from_a_function() {
    assert_error!(
        r#"
        fn foo(a: u32, b: u32) -> u32 {
            true
        }

        fn main() {
            println!("{}", foo(10, 20));
        }
        "#,
        rustc: [
            "mismatched types",
            "expected `u32`, found `bool`",
        ],
        @"
    Error: type mismatch: expected `u32`, provided `bool`
       ╭─[ main.rs:2:5 ]
       │
     2 │     true
       │     ──┬─
       │       ╰─── type mismatch
       │
       ├─[ main.rs:2:5 ]
       │
     1 │ fn foo(a: u32, b: u32) -> u32 {
       │                           ─┬─
       │                            ╰─── expected `u32` because of return type
    ───╯
    "
    );
}

#[test]
fn function_return() {
    assert_output(
        r#"
        fn x() -> u32 {
            println!("{}", 1);
            return 42;
            println!("{}", 2);
            43
        }

        fn main() {
            println!("{}", x());
        }
        "#,
        "
        1
        42
        ",
    );
}

#[test]
fn function_empty_return() {
    assert_output(
        r#"
        fn x() {
            println!("{}", 1);
            return;
            println!("{}", 2);
        }

        fn main() {
            x();
        }
        "#,
        "1",
    );
}

#[test]
fn incorrect_empty_early_return_from_a_function() {
    assert_error!(
        r#"
        fn foo(a: u32, b: u32) -> u32 {
            if a == b {
                return;
            }
            1
        }

        fn main() {
            println!("{}", foo(1, 1));
        }
        "#,
        rustc: "`return;` in a function whose return type is not `()`",
        @"
    Error: type mismatch: expected `u32`, provided `()`
       ╭─[ main.rs:3:9 ]
       │
     3 │         return;
       │         ───┬──
       │            ╰──── type mismatch
    ───╯
    "
    );
}

#[test]
fn incorrect_early_return_type_from_a_function() {
    assert_error!(
        r#"
        fn foo(a: u32, b: u32) -> u32 {
            if a == b {
                return true;
            }
            1
        }

        fn main() {
            println!("{}", foo(1, 1));
        }
        "#,
        rustc: [
            "mismatched types",
            "expected `u32`, found `bool`",
        ],
        @"
    Error: type mismatch: expected `u32`, provided `bool`
       ╭─[ main.rs:3:16 ]
       │
     3 │         return true;
       │                ──┬─
       │                  ╰─── type mismatch
       │
       ├─[ main.rs:3:16 ]
       │
     1 │ fn foo(a: u32, b: u32) -> u32 {
       │                           ─┬─
       │                            ╰─── expected `u32` because of return type
    ───╯
    "
    );
}

#[test]
fn generic_function_parameter_not_inferrable_from_call() {
    assert_error!(
        r#"
        fn f<T>() {}
        fn main() {
            f();
        }
        "#,
        rustc: [
            "type annotations needed",
            "cannot infer type of the type parameter `T` declared on the function `f`",
        ],
        @"
    Error: type annotations needed: cannot infer generic parameter `T` of function `f`
       ╭─[ main.rs:3:5 ]
       │
     3 │     f();
       │     ┬
       │     ╰── consider specifying the generic argument `T`
       │
       ├─[ main.rs:3:5 ]
       │
     1 │ fn f<T>() {}
       │      ┬
       │      ╰── generic parameter defined here
    ───╯
    "
    );
}

#[test]
fn argument_patterns() {
    assert_output(
        r#"
        struct Point {
            x: u32,
            y: u32,
        }
        struct Wrapper(u32);

        fn tuple((a, b): (u32, u32)) -> u32 {
            a * 10 + b
        }
        fn struct_(Point { x, y: mut y2 }: Point) -> u32 {
            y2 += 1;
            x * 10 + y2
        }
        fn tuple_struct(Wrapper(value): Wrapper, _: u32) -> u32 {
            value
        }
        fn nested(((a, b), c): ((u32, u32), u32)) -> u32 {
            a + b + c
        }
        fn generic<T>((a, _): (T, u32)) -> T {
            a
        }

        impl Point {
            fn add(&self, (dx, dy): (u32, u32)) -> Point {
                Point {
                    x: self.x + dx,
                    y: self.y + dy,
                }
            }
        }

        fn main() {
            println!("{}", tuple((1, 2)));
            println!("{}", struct_(Point { x: 3, y: 4 }));
            println!("{}", tuple_struct(Wrapper(6), 7));
            println!("{}", nested(((1, 10), 100)));
            println!("{}", generic(("generic", 1)));
            let p = Point { x: 1, y: 2 }.add((10, 20));
            println!("{}", p.x);
            println!("{}", p.y);
        }
        "#,
        "
        12
        35
        6
        111
        generic
        11
        22
        ",
    );
}
