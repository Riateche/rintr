use {
    crate::runner::{execute, execute_expecting_error, strip_code_block},
    insta::assert_snapshot,
};

#[test]
fn self_type_in_struct_impl() {
    assert_eq!(
        execute(
            r#"
            struct S {
                value: u32,
            }
            impl S {
                fn f() -> Self {
                    S { value: 1 }
                }
                fn f2() -> Self {
                    Self { value: 2 }
                }
                fn f3(&self, other: &Self) {
                    println!("{}", self);
                    println!("{}", other);
                }
                fn f4(self: &Self) {
                    println!("{}", self);
                }
                fn f5() -> Self {
                    Self::C
                }

                const C: Self = Self { value: 42 };
                const D: Self = S { value: 43 };
                const E: S = Self { value: 44 };
            }
            fn main() {
                println!("{}", S::f());
                println!("{}", S::f2());
                S { value: 3 }.f3(&S { value: 4 });
                S { value: 3 }.f4();
                println!("{}", S::C);
                println!("{}", S::D);
                println!("{}", S::E);
                println!("{}", S::f5());
            }
            "#,
        ),
        strip_code_block(
            "
            S { value: 1 }
            S { value: 2 }
            S { value: 3 }
            S { value: 4 }
            S { value: 3 }
            S { value: 42 }
            S { value: 43 }
            S { value: 44 }
            S { value: 42 }
            "
        )
    );
}

#[test]
fn self_type_in_enum_impl() {
    assert_eq!(
        execute(
            r#"
            enum S {
                A(u32),
                B { v: bool },
                C,
            }
            impl S {
                fn f() -> Self {
                    S::C
                }
                fn f2a() -> Self {
                    Self::A(1)
                }
                fn f2b() -> Self {
                    Self::B { v: true }
                }
                fn f2c() -> Self {
                    Self::C
                }
                fn f3(self) {
                    match self {
                        Self::C => println!("{}", 1),
                        _ => println!("{}", 0),
                    }
                }

                const D: Self = Self::C;
            }
            fn main() {
                println!("{}", S::f());
                println!("{}", S::f2a());
                println!("{}", S::f2b());
                println!("{}", S::f2c());
                S::A(2).f3();
                S::B { v: true }.f3();
                S::C.f3();
                println!("{}", S::D);
            }
            "#,
        ),
        strip_code_block(
            "
            C
            A(1)
            B { v: true }
            C
            0
            0
            1
            C
            "
        )
    );
}

#[test]
fn self_type_not_allowed_in_module() {
    assert_snapshot!(execute_expecting_error(
    r#"
    fn a() -> Self {
        1
    }
    fn main() {
        a();
    }
    "#),

    @"
    Error: cannot find type `Self` in this scope
       ╭─[ main.rs:1:11 ]
       │
     1 │ fn a() -> Self {
       │           ──┬─
       │             ╰─── `Self` is only available in impls, traits, and type definitions
    ───╯
    ");
}

#[test]
fn self_type_not_allowed_in_import() {
    assert_snapshot!(execute_expecting_error(
    r#"
    struct S;
    impl S {
        fn a() {
            use Self as A;
        }
    }
    fn main() {
        S::a();
    }
    "#),

    @"
    Error: expected one of: identifier, `self`, `super`, `crate`, `try`, `*`, curly braces
       ╭─[ main.rs:4:13 ]
       │
     4 │         use Self as A;
       │             ──┬─
       │               ╰─── invalid syntax
    ───╯
    ");
}

#[test]
fn self_type_not_allowed_in_visibility() {
    assert_snapshot!(execute_expecting_error(
    r#"
    struct S;
    impl S {
        pub(in Self) fn a() {
        }
    }
    fn main() {
        S::a();
    }
    "#),

    @"
    Error: cannot find `a` in `crate::S`
       ╭─[ main.rs:7:8 ]
       │
     7 │     S::a();
       │        ┬
       │        ╰── not found
       │
       ├─[ main.rs:7:8 ]
       │
     3 │     pub(in Self) fn a() {
       │                     ┬
       │                     ╰── method `a` is unavailable: `Self` cannot be used in a visibility specifier
    ───╯
    ");
}

#[test]
fn self_type_as_struct_value() {
    assert_eq!(
        execute(
            r#"
            struct S;
            impl S {
                const A: Self = Self;
                fn b() -> Self {
                    Self
                }
            }
            fn main() {
                println!("{}", S::A);
                println!("{}", S::b());
            }
            "#
        ),
        "S\nS\n"
    );
}

#[test]
fn self_type_enum_not_allowed_as_value() {
    assert_snapshot!(execute_expecting_error(
    r#"
    enum S { A, B }
    impl S {
        fn a() -> Self {
            Self
        }
    }
    fn main() {
        S::a();
    }
    "#),

    @"
    Error: expected value, found enum `crate::S`
       ╭─[ main.rs:4:9 ]
       │
     4 │         Self
       │         ──┬─
       │           ╰─── not a value
    ───╯
    ");
}

#[test]
fn self_type_struct_not_allowed_as_value() {
    assert_snapshot!(execute_expecting_error(
    r#"
    struct S { value: u32, }
    impl S {
        fn a() -> Self {
            Self
        }
    }
    fn main() {
        S::a();
    }
    "#),

    @"
    Error: expected value, found struct `crate::S`
       ╭─[ main.rs:4:9 ]
       │
     4 │         Self
       │         ──┬─
       │           ╰─── not a value
    ───╯
    ");
}
