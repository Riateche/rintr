use {
    crate::runner::{execute, execute_expecting_error},
    insta::assert_snapshot,
};

#[test]
fn invalid_visibility_pub_empty() {
    assert_snapshot!(execute_expecting_error(
    r#"
    pub() fn x() {}
    fn main() {
        x();
    }
    "#,
    ),
    @"
    Error: expected one of: `fn`, `extern`, `use`, `static`, `const`, `unsafe`, `mod`, `type`, `struct`, `enum`, `union`, `trait`, `auto`, `impl`, `default`, `macro`
       ╭─[ main.rs:1:4 ]
       │
     1 │ pub() fn x() {}
       │    ┬
       │    ╰── invalid syntax
    ───╯
    "
    );
}
#[test]
fn invalid_visibility_no_in_regular_ident() {
    assert_snapshot!(execute_expecting_error(
    r#"
    pub(abc) fn x() {}
    fn main() {
        x();
    }
    "#,
    ),
    @"
    Error: expected one of: `fn`, `extern`, `use`, `static`, `const`, `unsafe`, `mod`, `type`, `struct`, `enum`, `union`, `trait`, `auto`, `impl`, `default`, `macro`
       ╭─[ main.rs:1:4 ]
       │
     1 │ pub(abc) fn x() {}
       │    ┬
       │    ╰── invalid syntax
    ───╯
    "
    );
}
#[test]
fn invalid_visibility_no_in_regular_ident_existing_module_above() {
    assert_snapshot!(execute_expecting_error(
    r#"
    mod abc;
    pub(abc) fn x() {}
    fn main() {
        x();
    }
    "#,
    ),
    @"
    Error: expected one of: `fn`, `extern`, `use`, `static`, `const`, `unsafe`, `mod`, `type`, `struct`, `enum`, `union`, `trait`, `auto`, `impl`, `default`, `macro`
       ╭─[ main.rs:2:4 ]
       │
     2 │ pub(abc) fn x() {}
       │    ┬
       │    ╰── invalid syntax
    ───╯
    "
    );
}
#[test]
fn invalid_visibility_no_in_regular_ident_existing_module_below() {
    assert_snapshot!(execute_expecting_error(
    r#"
    pub(abc) fn x() {}
    mod abc;
    fn main() {
        x();
    }
    "#,
    ),
    @"
    Error: expected one of: `fn`, `extern`, `use`, `static`, `const`, `unsafe`, `mod`, `type`, `struct`, `enum`, `union`, `trait`, `auto`, `impl`, `default`, `macro`
       ╭─[ main.rs:1:4 ]
       │
     1 │ pub(abc) fn x() {}
       │    ┬
       │    ╰── invalid syntax
    ───╯
    "
    );
}
#[test]
#[expect(non_snake_case)]
fn invalid_visibility_pub_Self() {
    assert_snapshot!(execute_expecting_error(
    r#"
    pub(Self) fn x() {}
    fn main() {
        x();
    }
    "#,
    ),
    @"
    Error: expected one of: `fn`, `extern`, `use`, `static`, `const`, `unsafe`, `mod`, `type`, `struct`, `enum`, `union`, `trait`, `auto`, `impl`, `default`, `macro`
       ╭─[ main.rs:1:4 ]
       │
     1 │ pub(Self) fn x() {}
       │    ┬
       │    ╰── invalid syntax
    ───╯
    "
    );
}
#[test]
fn invalid_visibility_pub_in_struct() {
    assert_snapshot!(execute_expecting_error(
    r#"
    struct A {}
    pub(in A) fn x() {}
    fn main() {
        x();
    }
    "#,
    ),
    @"
    Error: expected module, found struct `crate::A`
       ╭─[ main.rs:2:8 ]
       │
     2 │ pub(in A) fn x() {}
       │        ┬
       │        ╰── not a module
    ───╯
    "
    );
}
#[test]
fn invalid_visibility_pub_in_super() {
    assert_snapshot!(execute_expecting_error(
    r#"
    pub(in super) fn x() {}
    fn main() {
        x();
    }
    "#,
    ),
    @"
    Error: too many leading `super` keywords
       ╭─[ main.rs:1:8 ]
       │
     1 │ pub(in super) fn x() {}
       │        ──┬──
       │          ╰──── too many `super`
    ───╯
    "
    );
}
#[test]
fn invalid_visibility_pub_super() {
    assert_snapshot!(execute_expecting_error(
    r#"
    pub(super) fn x() {}
    fn main() {
        x();
    }
    "#,
    ),
    @"
    Error: too many leading `super` keywords
       ╭─[ main.rs:1:5 ]
       │
     1 │ pub(super) fn x() {}
       │     ──┬──
       │       ╰──── too many `super`
    ───╯
    "
    );
}
#[test]
#[expect(non_snake_case)]
fn invalid_visibility_pub_in_Self() {
    assert_snapshot!(execute_expecting_error(
    r#"
    pub(in Self) fn x() {}
    fn main() {
        x();
    }
    "#,
    ),
    @"
    Error: unsupported path starting with Self
       ╭─[ main.rs:1:8 ]
       │
     1 │ pub(in Self) fn x() {}
       │        ──┬─
       │          ╰─── unsupported
    ───╯
    "
    );
}

#[test]
fn invalid_visibility_pub_super_super() {
    assert_snapshot!(execute_expecting_error(
    r#"
    pub(super::super) fn x() {}
    fn main() {
        x();
    }
    "#,
    ),
    @"
    Error: expected one of: `fn`, `extern`, `use`, `static`, `const`, `unsafe`, `mod`, `type`, `struct`, `enum`, `union`, `trait`, `auto`, `impl`, `default`, `macro`
       ╭─[ main.rs:1:4 ]
       │
     1 │ pub(super::super) fn x() {}
       │    ┬
       │    ╰── invalid syntax
    ───╯
    "
    );
}
#[test]
fn invalid_visibility_pub_no_in_super_super() {
    assert_snapshot!(execute_expecting_error(
    r#"
    mod a {
        pub mod b {
            pub(super::super) fn x() {}
        }
    }
    fn main() {
        a::b::x();
    }
    "#,
    ),
    @"
    Error: expected one of: `fn`, `extern`, `use`, `static`, `const`, `unsafe`, `mod`, `type`, `struct`, `enum`, `union`, `trait`, `auto`, `impl`, `default`, `macro`
       ╭─[ main.rs:3:12 ]
       │
     3 │         pub(super::super) fn x() {}
       │            ┬
       │            ╰── invalid syntax
    ───╯
    "
    );
}

// All of these have the same effect.
const PRIVATE_VISIBILITIES: &[&str] = &["", "pub(in crate::a) ", "pub(in self) "];

#[test]
fn private() {
    for vis in PRIVATE_VISIBILITIES {
        println!("checking {vis:?}");
        assert_eq!(
            execute(
                &r#"
                mod a {
                    $visfn func() {
                        println!("{}", 1);
                    }
                    pub fn test1() {
                        func();
                    }
                    pub mod b {
                        pub fn test2() {
                            crate::a::func();
                            super::func();
                        }
                        pub mod c {
                            pub fn test3() {
                                crate::a::func();
                                super::super::func();
                            }
                        }
                    }
                    pub mod b2 {
                        use super::func;
                        pub fn test4() {
                            func();
                        }
                    }
                }

                fn main() {
                    a::test1();
                    a::b::test2();
                    a::b::c::test3();
                    a::b2::test4();
                }
                "#
                .replace("$vis", vis),
            ),
            "1\n1\n1\n1\n1\n1\n"
        );
    }
}

#[test]
fn private_not_available_outside_two_modules() {
    let code = r#"
        mod a {
            pub mod b {
                $visfn func() {
                    println!("{}", 1);
                }
            }
        }
        fn main() {
            a::b::func();
        }
        "#;

    assert_snapshot!(
        execute_expecting_error(&code.replace("$vis", PRIVATE_VISIBILITIES[0])),
        @"
        Error: cannot find `func` in `crate::a::b`
           ╭─[ main.rs:9:11 ]
           │
         9 │     a::b::func();
           │           ──┬─
           │             ╰─── not found
        ───╯
        "
    );
    assert_snapshot!(
        execute_expecting_error(&code.replace("$vis", PRIVATE_VISIBILITIES[1])),
        @"
        Error: cannot find `func` in `crate::a::b`
           ╭─[ main.rs:9:11 ]
           │
         9 │     a::b::func();
           │           ──┬─
           │             ╰─── not found
        ───╯
        "
    );
    assert_snapshot!(
        execute_expecting_error(&code.replace("$vis", PRIVATE_VISIBILITIES[2])),
        @"
        Error: cannot find `func` in `crate::a::b`
           ╭─[ main.rs:9:11 ]
           │
         9 │     a::b::func();
           │           ──┬─
           │             ╰─── not found
        ───╯
        "
    );
    assert_eq!(PRIVATE_VISIBILITIES.len(), 3, "update test if changed");
}

#[test]
fn private_not_available_outside_module() {
    let code = r#"
    mod a {
        pub fn test1() {
            b::func();
        }
        pub mod b {
            fn func() {
                println!("{}", 1);
            }

        }
    }
    fn main() {
        a::test1();
    }
    "#;

    assert_snapshot!(
        execute_expecting_error(&code.replace("$vis", PRIVATE_VISIBILITIES[0])),
        @"
    Error: cannot find `func` in `crate::a::b`
       ╭─[ main.rs:3:12 ]
       │
     3 │         b::func();
       │            ──┬─
       │              ╰─── not found
    ───╯
    "
    );
    assert_snapshot!(
        execute_expecting_error(&code.replace("$vis", PRIVATE_VISIBILITIES[1])),
        @"
    Error: cannot find `func` in `crate::a::b`
       ╭─[ main.rs:3:12 ]
       │
     3 │         b::func();
       │            ──┬─
       │              ╰─── not found
    ───╯
    "
    );
    assert_snapshot!(
        execute_expecting_error(&code.replace("$vis", PRIVATE_VISIBILITIES[2])),
        @"
    Error: cannot find `func` in `crate::a::b`
       ╭─[ main.rs:3:12 ]
       │
     3 │         b::func();
       │            ──┬─
       │              ╰─── not found
    ───╯
    "
    );
    assert_eq!(PRIVATE_VISIBILITIES.len(), 3, "update test if changed");
}

#[test]
fn private_not_importable_outside_module() {
    let code = r#"
    mod a {
        use b::func;
        pub mod b {
            fn func() {
                println!("{}", 1);
            }

        }
    }
    fn main() {
    }
    "#;

    assert_snapshot!(
        execute_expecting_error(&code.replace("$vis", PRIVATE_VISIBILITIES[0])),
        @"
    Error: cannot find `func` in `crate::a::b`
       ╭─[ main.rs:2:12 ]
       │
     2 │     use b::func;
       │            ──┬─
       │              ╰─── not found
    ───╯
    "
    );
    assert_snapshot!(
        execute_expecting_error(&code.replace("$vis", PRIVATE_VISIBILITIES[1])),
        @"
    Error: cannot find `func` in `crate::a::b`
       ╭─[ main.rs:2:12 ]
       │
     2 │     use b::func;
       │            ──┬─
       │              ╰─── not found
    ───╯
    "
    );
    assert_snapshot!(
        execute_expecting_error(&code.replace("$vis", PRIVATE_VISIBILITIES[2])),
        @"
    Error: cannot find `func` in `crate::a::b`
       ╭─[ main.rs:2:12 ]
       │
     2 │     use b::func;
       │            ──┬─
       │              ╰─── not found
    ───╯
    "
    );
    assert_eq!(PRIVATE_VISIBILITIES.len(), 3, "update test if changed");
}

#[test]
fn private_not_importable_outside_two_modules() {
    let code = r#"
    mod a {
        pub mod b {
            fn func() {
                println!("{}", 1);
            }

        }
    }
    use a::b::func;
    fn main() {
    }
    "#;

    assert_snapshot!(
        execute_expecting_error(&code.replace("$vis", PRIVATE_VISIBILITIES[0])),
        @"
    Error: cannot find `func` in `crate::a::b`
       ╭─[ main.rs:9:11 ]
       │
     9 │ use a::b::func;
       │           ──┬─
       │             ╰─── not found
    ───╯
    "
    );
    assert_snapshot!(
        execute_expecting_error(&code.replace("$vis", PRIVATE_VISIBILITIES[1])),
        @"
    Error: cannot find `func` in `crate::a::b`
       ╭─[ main.rs:9:11 ]
       │
     9 │ use a::b::func;
       │           ──┬─
       │             ╰─── not found
    ───╯
    "
    );
    assert_snapshot!(
        execute_expecting_error(&code.replace("$vis", PRIVATE_VISIBILITIES[2])),
        @"
    Error: cannot find `func` in `crate::a::b`
       ╭─[ main.rs:9:11 ]
       │
     9 │ use a::b::func;
       │           ──┬─
       │             ╰─── not found
    ───╯
    "
    );
    assert_eq!(PRIVATE_VISIBILITIES.len(), 3, "update test if changed");
}
