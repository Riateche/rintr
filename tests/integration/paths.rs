use crate::{assert_error, runner::assert_output};

#[test]
fn resolves_type_from_module() {
    assert_output(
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
        "A",
    );
}

#[test]
fn resolves_type_from_crate_root() {
    assert_output(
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
        "B",
    );
}

#[test]
fn resolves_types_with_keywords() {
    assert_output(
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

        fn main() {
            println!("{}", 1);
        }
        "#,
        "1",
    );
}

#[test]
fn resolves_value_ignoring_type() {
    assert_output(
        r#"
        enum X { A, B }
        fn main() {
            let X = 1_u32;
            println!("{}", X);
        }
        "#,
        "1",
    );
}

#[test]
fn resolves_function_ignoring_module() {
    assert_output(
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
        "
        3
        4
        4
        ",
    );
}

#[test]
fn resolves_type_ignoring_value() {
    assert_output(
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
        "
        A
        B
        ",
    );
}

#[test]
fn disallows_unknown_type() {
    assert_error!(
        r#"
        fn f() -> Unknown {
        }
        fn main() {
            f();
        }
        "#,
        @"
    Error: cannot find `Unknown` in current scope
       ╭─[ main.rs:1:11 ]
       │
     1 │ fn f() -> Unknown {
       │           ───┬───
       │              ╰───── not found
    ───╯
    "
    );
}

#[test]
fn disallows_unknown_type_in_module() {
    assert_error!(
        r#"
        mod mod1 {}
        fn f() -> mod1::Unknown {
        }
        fn main() {
            f();
        }
        "#,
        @"
    Error: cannot find `Unknown` in `crate::mod1`
       ╭─[ main.rs:2:17 ]
       │
     2 │ fn f() -> mod1::Unknown {
       │                 ───┬───
       │                    ╰───── not found
    ───╯
    "
    );
}

#[test]
fn disallows_type_as_function() {
    // TODO: improve error message: "expected value, found type"
    assert_error!(
        r#"
        enum X {}
        fn main() {
            let a = X();
        }
        "#,
        @"
    Error: cannot find `X` in current scope
       ╭─[ main.rs:3:13 ]
       │
     3 │     let a = X();
       │             ┬
       │             ╰── not found
    ───╯
    "
    );
}

#[test]
fn disallows_type_as_trait() {
    assert_error!(
        r#"
        enum X { }
        struct S;
        impl X for S {
            fn f(self) {}
        }
        fn main() {
            S.f();
        }
        "#,
        @"
    Error: no method `f` found for struct `crate::S` in the current scope
       ╭─[ main.rs:7:7 ]
       │
     7 │     S.f();
       │       ┬
       │       ╰── unresolved name
    ───╯
    "
    );
}

#[test]
fn disallows_module_as_trait() {
    assert_error!(
        r#"
        mod mod1 {}
        struct S;
        impl mod1 for S {
            fn f(self) {}
        }
        fn main() {
            S.f();
        }
        "#,
        @"
    Error: no method `f` found for struct `crate::S` in the current scope
       ╭─[ main.rs:7:7 ]
       │
     7 │     S.f();
       │       ┬
       │       ╰── unresolved name
    ───╯
    "
    );
}

#[test]
fn disallows_module_as_type() {
    assert_error!(
        r#"
        mod mod1 {}
        fn f() -> mod1 {
        }
        fn main() {
            f();
        }
        "#,
        @"
    Error: expected type, provided module `crate::mod1`
       ╭─[ main.rs:2:11 ]
       │
     2 │ fn f() -> mod1 {
       │           ──┬─
       │             ╰─── not a type
    ───╯
    "
    );
}

#[test]
fn disallows_crate_as_type() {
    assert_error!(
        r#"
        fn f() -> crate {
        }
        fn main() {
            f();
        }
        "#,
        @"
    Error: expected type, provided crate root module
       ╭─[ main.rs:1:11 ]
       │
     1 │ fn f() -> crate {
       │           ──┬──
       │             ╰──── not a type
    ───╯
    "
    );
}

#[test]
fn disallows_self_as_type() {
    assert_error!(
        r#"
        fn f() -> self {
        }
        fn main() {
            f();
        }
        "#,
        @"
    Error: expected type, provided crate root module
       ╭─[ main.rs:1:11 ]
       │
     1 │ fn f() -> self {
       │           ──┬─
       │             ╰─── not a type
    ───╯
    "
    );
}

#[test]
fn disallows_self_in_middle() {
    assert_error!(
        r#"
        mod mod1 {
            enum Y { a, b }
        }
        struct X {
            a: mod1::self::Y,
        }
        fn main() {
            X {};
        }
        "#,
        @"
    Error: `self` in paths can only be used in start position
       ╭─[ main.rs:5:14 ]
       │
     5 │     a: mod1::self::Y,
       │              ──┬─
       │                ╰─── invalid path
    ───╯
    "
    );
}

#[test]
fn disallows_super_in_middle() {
    assert_error!(
        r#"
        mod mod1 {
            enum Y { a, b }
        }
        struct X {
            a: mod1::super::Y,
        }
        fn main() {
            X {};
        }
        "#,
        @"
    Error: `super` in paths can only be used in start position
       ╭─[ main.rs:5:14 ]
       │
     5 │     a: mod1::super::Y,
       │              ──┬──
       │                ╰──── invalid path
    ───╯
    "
    );
}

#[test]
fn disallows_crate_in_middle() {
    assert_error!(
        r#"
        mod mod1 {
            enum Y { a, b }
        }
        struct X {
            a: mod1::crate::Y,
        }
        fn main() {
            X {};
        }
        "#,
        @"
    Error: `crate` in paths can only be used in start position
       ╭─[ main.rs:5:14 ]
       │
     5 │     a: mod1::crate::Y,
       │              ──┬──
       │                ╰──── invalid path
    ───╯
    "
    );
}

#[test]
#[expect(non_snake_case)]
fn disallows_Self_in_middle() {
    assert_error!(
        r#"
        mod mod1 {
            enum Y { a, b }
        }
        struct X {
            a: mod1::Self::Y,
        }
        fn main() {
            X {};
        }
        "#,
        @"
    Error: `Self` in paths can only be used in start position
       ╭─[ main.rs:5:14 ]
       │
     5 │     a: mod1::Self::Y,
       │              ──┬─
       │                ╰─── invalid path
    ───╯
    "
    );
}

#[test]
fn disallows_too_many_super() {
    assert_error!(
        r#"
        enum Y { A, B }
        struct X {
            a: super::Y,
        }
        fn main() {
            X {};
        }
        "#,
        @"
    Error: too many leading `super` keywords
       ╭─[ main.rs:3:8 ]
       │
     3 │     a: super::Y,
       │        ──┬──
       │          ╰──── too many `super`
    ───╯
    "
    );
}

#[test]
fn disallows_too_many_super_in_mod() {
    assert_error!(
        r#"
        enum Y { A, B }
        mod mod1 {
            pub struct X {
                a: super::super::Y,
            }
        }
        fn main() {
            mod1::X {};
        }
        "#,
        @"
    Error: too many leading `super` keywords
       ╭─[ main.rs:4:19 ]
       │
     4 │         a: super::super::Y,
       │                   ──┬──
       │                     ╰──── too many `super`
    ───╯
    "
    );
}

#[test]
fn disallows_too_many_super_after_self() {
    assert_error!(
        r#"
        enum Y { A, B }
        mod mod1 {
            pub struct X {
                a: self::super::super::Y,
            }
        }
        fn main() {
            mod1::X {};
        }
        "#,
        @"
    Error: too many leading `super` keywords
       ╭─[ main.rs:4:25 ]
       │
     4 │         a: self::super::super::Y,
       │                         ──┬──
       │                           ╰──── too many `super`
    ───╯
    "
    );
}

#[test]
fn disallows_path_into_enum_variant() {
    assert_error!(
        r#"
        enum X { A, B }
        fn main() {
            X::A::C;
        }
        "#,
        @"
    Error: cannot find `C` in enum variant `crate::X::A`
       ╭─[ main.rs:3:11 ]
       │
     3 │     X::A::C;
       │           ┬
       │           ╰── cannot descend into enum variant
    ───╯
    "
    );
}

#[test]
fn lang_prelude_fallback() {
    assert_output(
        r#"
        mod f64 {
            pub const X: u32 = 1;
        }

        fn main() {
            println!("{}", f64::X);
            let y: f64 = 2.0;
            println!("{}", y);
        }
        "#,
        "
        1
        2.0
        ",
    );
}
