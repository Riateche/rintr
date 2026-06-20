use {
    crate::runner::{execute, execute_expecting_error, execute_expecting_no_output},
    insta::assert_snapshot,
};

#[test]
fn resolves_type_from_module() {
    assert_eq!(
        execute(
            r#"
            mod mod1 {
                pub enum X { A, B }
            }
            fn f() -> mod1::X {
                mod1::X::A
            }
            fn main() {
                println!("{}", f());
            }
            "#,
        ),
        "A\n"
    );
}

#[test]
fn resolves_type_from_crate_root() {
    assert_eq!(
        execute(
            r#"
            mod mod1 {
                pub enum X { A, B }
            }
            mod mod2 {
                pub fn f() -> crate::mod1::X {
                    crate::mod1::X::B
                }
            }
            fn main() {
                println!("{}", mod2::f());
            }
            "#,
        ),
        "B\n"
    );
}

#[test]
fn resolves_types_with_keywords() {
    execute_expecting_no_output(
        r#"
        mod mod1 {
            pub enum X { A, B }
        }
        mod mod2 {
            pub enum Y { A, B }
            struct S {
                a: super::mod1::X,
                b: self::super::mod1::X,
                c: Y,
                d: self::Y,
            }
        }

        fn main() {}
        "#,
    );
}

#[test]
fn resolves_value_ignoring_type() {
    assert_eq!(
        execute(
            r#"
            enum X { A, B }
            fn main() {
                let X = 1_u32;
                println!("{}", X);
            }
            "#,
        ),
        "1\n"
    );
}

#[test]
fn resolves_function_ignoring_module() {
    assert_eq!(
        execute(
            r#"
            fn name1() -> u32 {
                3_u32
            }
            mod name1 {
                pub fn name1() -> u32 {
                    4_u32
                }
            }

            fn main() {
                println!("{}", name1());
                println!("{}", name1::name1());
                println!("{}", crate::name1::name1());
            }
            "#,
        ),
        "3\n4\n4\n"
    );
}

#[test]
fn resolves_type_ignoring_value() {
    assert_eq!(
        execute(
            r#"
            enum X { A, B }
            fn main() {
                let X = 1_u32;

                fn f() -> X {
                    X::B
                }

                println!("{}", X::A);
                println!("{}", f());
            }
            "#,
        ),
        "A\nB\n"
    );
}

#[test]
fn disallows_unknown_type() {
    assert_snapshot!(execute_expecting_error(
    r#"
    fn f() -> Unknown {
    }
    "#),

    @"
    Error: cannot find `Unknown` in current scope
       ╭─[ main.rs:1:11 ]
       │
     1 │ fn f() -> Unknown {
       │           ───┬───
       │              ╰───── not found
    ───╯
    ");
}

#[test]
fn disallows_unknown_type_in_module() {
    assert_snapshot!(execute_expecting_error(
    r#"
    mod mod1 {}
    fn f() -> mod1::Unknown {
    }
    "#),

    @"
    Error: cannot find `Unknown` in `crate::mod1`
       ╭─[ main.rs:2:17 ]
       │
     2 │ fn f() -> mod1::Unknown {
       │                 ───┬───
       │                    ╰───── not found
    ───╯
    ");
}

#[test]
fn disallows_type_as_function() {
    assert_snapshot!(execute_expecting_error(
    r#"
    enum X {}
    fn main() {
        let a = X();
    }
    "#),

    // TODO: improve error message: "expected value, found type"
    @"
    Error: cannot find `X` in current scope
       ╭─[ main.rs:3:13 ]
       │
     3 │     let a = X();
       │             ┬
       │             ╰── not found
    ───╯
    ");
}

#[test]
fn disallows_type_as_trait() {
    assert_snapshot!(execute_expecting_error(
    r#"
    enum X {}
    struct S;
    impl X for S {}
    "#),

    @"
    Error: expected trait, found enum `crate::X`
       ╭─[ main.rs:3:6 ]
       │
     3 │ impl X for S {}
       │      ┬
       │      ╰── not a trait
    ───╯
    ");
}

#[test]
fn disallows_module_as_trait() {
    assert_snapshot!(execute_expecting_error(
    r#"
    mod mod1 {}
    struct S;
    impl mod1 for S {}
    "#),

    @"
    Error: expected trait, found module `crate::mod1`
       ╭─[ main.rs:3:6 ]
       │
     3 │ impl mod1 for S {}
       │      ──┬─
       │        ╰─── not a trait
    ───╯
    ");
}

#[test]
fn disallows_module_as_type() {
    assert_snapshot!(execute_expecting_error(
    r#"
    mod mod1 {}
    fn f() -> mod1 {
    }
    "#),

    @"
    Error: expected type, found module `crate::mod1`
       ╭─[ main.rs:2:11 ]
       │
     2 │ fn f() -> mod1 {
       │           ──┬─
       │             ╰─── not a type
    ───╯
    ");

    assert_snapshot!(execute_expecting_error(
    r#"
    fn f() -> crate {
    }
    "#),

    @"
    Error: expected type, found crate root module
       ╭─[ main.rs:1:11 ]
       │
     1 │ fn f() -> crate {
       │           ──┬──
       │             ╰──── not a type
    ───╯
    ");

    assert_snapshot!(execute_expecting_error(
    r#"
    fn f() -> self {
    }
    "#),

    @"
    Error: expected type, found crate root module
       ╭─[ main.rs:1:11 ]
       │
     1 │ fn f() -> self {
       │           ──┬─
       │             ╰─── not a type
    ───╯
    ");
}

#[test]
fn disallows_keyword_in_middle() {
    assert_snapshot!(execute_expecting_error(
    r#"
    mod mod1 {
        enum Y { a, b }
    }
    struct X {
        a: mod1::self::Y,
    }
    "#),

    @"
    Error: `self` in paths can only be used in start position
       ╭─[ main.rs:5:14 ]
       │
     5 │     a: mod1::self::Y,
       │              ──┬─
       │                ╰─── invalid path
    ───╯
    ");

    assert_snapshot!(execute_expecting_error(
    r#"
    mod mod1 {
        enum Y { a, b }
    }
    struct X {
        a: mod1::super::Y,
    }
    "#),

    @"
    Error: `super` in paths can only be used in start position
       ╭─[ main.rs:5:14 ]
       │
     5 │     a: mod1::super::Y,
       │              ──┬──
       │                ╰──── invalid path
    ───╯
    ");

    assert_snapshot!(execute_expecting_error(
    r#"
    mod mod1 {
        enum Y { a, b }
    }
    struct X {
        a: mod1::crate::Y,
    }
    "#),

    @"
    Error: `crate` in paths can only be used in start position
       ╭─[ main.rs:5:14 ]
       │
     5 │     a: mod1::crate::Y,
       │              ──┬──
       │                ╰──── invalid path
    ───╯
    ");

    assert_snapshot!(execute_expecting_error(
    r#"
    mod mod1 {
        enum Y { a, b }
    }
    struct X {
        a: mod1::Self::Y,
    }
    "#),

    @"
    Error: `Self` in paths can only be used in start position
       ╭─[ main.rs:5:14 ]
       │
     5 │     a: mod1::Self::Y,
       │              ──┬─
       │                ╰─── invalid path
    ───╯
    ");
}

#[test]
fn disallows_too_many_super() {
    assert_snapshot!(execute_expecting_error(
    r#"
    enum Y { A, B }
    struct X {
        a: super::Y,
    }
    "#),

    @"
    Error: too many leading `super` keywords
       ╭─[ main.rs:3:8 ]
       │
     3 │     a: super::Y,
       │        ──┬──
       │          ╰──── too many `super`
    ───╯
    ");

    assert_snapshot!(execute_expecting_error(
    r#"
    enum Y { A, B }
    mod mod1 {
        struct X {
            a: super::super::Y,
        }
    }
    "#),

    @"
    Error: too many leading `super` keywords
       ╭─[ main.rs:4:19 ]
       │
     4 │         a: super::super::Y,
       │                   ──┬──
       │                     ╰──── too many `super`
    ───╯
    ");

    assert_snapshot!(execute_expecting_error(
    r#"
    enum Y { A, B }
    mod mod1 {
        struct X {
            a: self::super::super::Y,
        }
    }
    "#),

    @"
    Error: too many leading `super` keywords
       ╭─[ main.rs:4:25 ]
       │
     4 │         a: self::super::super::Y,
       │                         ──┬──
       │                           ╰──── too many `super`
    ───╯
    ");
}
