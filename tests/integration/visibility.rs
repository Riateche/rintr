use {
    crate::{
        assert_error,
        crates::execute_with_dependency_expecting_error,
        runner::{assert_output, execute_expecting_error},
        rustc::Expect,
    },
    insta::assert_snapshot,
};

#[test]
fn invalid_visibility_pub_empty() {
    assert_error!(
        r#"
        pub() fn x() {}
        fn main() {
            x();
        }
        "#,
        rustc: "expected identifier, found `)`",
        @"
    Error: expected one of: `fn`, `extern`, `use`, `static`, `const`, `unsafe`, `mod`, `type`, `struct`, `enum`, `union`, `impl`, `trait`, `auto`, `macro`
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
    assert_error!(
        r#"
        pub(abc) fn x() {}
        fn main() {
            x();
        }
        "#,
        rustc: "incorrect visibility restriction",
        @"
    Error: expected one of: `fn`, `extern`, `use`, `static`, `const`, `unsafe`, `mod`, `type`, `struct`, `enum`, `union`, `impl`, `trait`, `auto`, `macro`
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
    assert_error!(
        r#"
        mod abc;
        pub(abc) fn x() {}
        fn main() {
            x();
        }
        "#,
        rustc: "incorrect visibility restriction",
        @"
    Error: expected one of: `fn`, `extern`, `use`, `static`, `const`, `unsafe`, `mod`, `type`, `struct`, `enum`, `union`, `impl`, `trait`, `auto`, `macro`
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
    assert_error!(
        r#"
        pub(abc) fn x() {}
        mod abc;
        fn main() {
            x();
        }
        "#,
        rustc: "incorrect visibility restriction",
        @"
    Error: expected one of: `fn`, `extern`, `use`, `static`, `const`, `unsafe`, `mod`, `type`, `struct`, `enum`, `union`, `impl`, `trait`, `auto`, `macro`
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
    assert_error!(
        r#"
        pub(Self) fn x() {}
        fn main() {
            x();
        }
        "#,
        rustc: "incorrect visibility restriction",
        @"
    Error: expected one of: `fn`, `extern`, `use`, `static`, `const`, `unsafe`, `mod`, `type`, `struct`, `enum`, `union`, `impl`, `trait`, `auto`, `macro`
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
    assert_error!(
        r#"
        struct A {}
        pub(in A) fn x() {}
        fn main() {
            x();
        }
        "#,
        rustc: "relative paths are not supported in visibilities in 2018 edition or later",
        @"
    Error: expected module, provided struct `crate::A`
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
    assert_error!(
        r#"
        #[rustfmt::skip]
        pub(in super) fn x() {}
        fn main() {
            x();
        }
        "#,
        rustc: fail,
        @"
    Error: too many leading `super` keywords
       ╭─[ main.rs:2:8 ]
       │
     2 │ pub(in super) fn x() {}
       │        ──┬──
       │          ╰──── too many `super`
    ───╯
    "
    );
}

#[test]
fn invalid_visibility_pub_super() {
    assert_error!(
        r#"
        pub(super) fn x() {}
        fn main() {
            x();
        }
        "#,
        rustc: fail,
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
    assert_error!(
        r#"
        pub(in Self) fn x() {}
        fn main() {
            x();
        }
        "#,
        rustc: "cannot find `Self` in this scope",
        @"
    Error: `Self` cannot be used in a visibility specifier
       ╭─[ main.rs:1:8 ]
       │
     1 │ pub(in Self) fn x() {}
       │        ──┬─
       │          ╰─── cannot use `Self` in a visibility specifier
    ───╯
    "
    );
}

#[test]
fn invalid_visibility_pub_super_super() {
    assert_error!(
        r#"
        pub(super::super) fn x() {}
        fn main() {
            x();
        }
        "#,
        rustc: "incorrect visibility restriction",
        @"
    Error: expected one of: `fn`, `extern`, `use`, `static`, `const`, `unsafe`, `mod`, `type`, `struct`, `enum`, `union`, `impl`, `trait`, `auto`, `macro`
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
    assert_error!(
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
        rustc: "incorrect visibility restriction",
        @"
    Error: expected one of: `fn`, `extern`, `use`, `static`, `const`, `unsafe`, `mod`, `type`, `struct`, `enum`, `union`, `impl`, `trait`, `auto`, `macro`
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
// `rustfmt` would turn `pub(in self)` into `pub(self)`.
const PRIVATE_VISIBILITIES: &[&str] = &["", "pub(in crate::a) ", "#[rustfmt::skip] pub(in self) "];

#[test]
fn visibility_private() {
    for vis in PRIVATE_VISIBILITIES {
        println!("checking {vis:?}");
        assert_output(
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
            "
            1
            1
            1
            1
            1
            1
            ",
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
        execute_expecting_error(
            &code.replace("$vis", PRIVATE_VISIBILITIES[0]),
            Expect::compile_error(&["function `func` is private"]),
        ),
        @"
    Error: cannot find `func` in `crate::a::b`
       ╭─[ main.rs:9:11 ]
       │
     9 │     a::b::func();
       │           ──┬─
       │             ╰─── not found
       │
       ├─[ main.rs:9:11 ]
       │
     3 │         fn func() {
       │            ──┬─
       │              ╰─── function `crate::a::b::func` is unavailable due to visibility specifier
    ───╯
    "
    );
    assert_snapshot!(
        execute_expecting_error(
            &code.replace("$vis", PRIVATE_VISIBILITIES[1]),
            Expect::compile_error(&["function `func` is private"]),
        ),
        @"
    Error: cannot find `func` in `crate::a::b`
       ╭─[ main.rs:9:11 ]
       │
     9 │     a::b::func();
       │           ──┬─
       │             ╰─── not found
       │
       ├─[ main.rs:9:11 ]
       │
     3 │         pub(in crate::a) fn func() {
       │                             ──┬─
       │                               ╰─── function `crate::a::b::func` is unavailable due to visibility specifier
    ───╯
    "
    );
    assert_snapshot!(
        execute_expecting_error(
            &code.replace("$vis", PRIVATE_VISIBILITIES[2]),
            Expect::compile_error(&["function `func` is private"]),
        ),
        @"
    Error: cannot find `func` in `crate::a::b`
       ╭─[ main.rs:9:11 ]
       │
     9 │     a::b::func();
       │           ──┬─
       │             ╰─── not found
       │
       ├─[ main.rs:9:11 ]
       │
     3 │         #[rustfmt::skip] pub(in self) fn func() {
       │                                          ──┬─
       │                                            ╰─── function `crate::a::b::func` is unavailable due to visibility specifier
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
        execute_expecting_error(
            &code.replace("$vis", PRIVATE_VISIBILITIES[0]),
            Expect::compile_error(&["function `func` is private"]),
        ),
        @"
    Error: cannot find `func` in `crate::a::b`
       ╭─[ main.rs:3:12 ]
       │
     3 │         b::func();
       │            ──┬─
       │              ╰─── not found
       │
     6 │         fn func() {
       │            ──┬─
       │              ╰─── function `crate::a::b::func` is unavailable due to visibility specifier
    ───╯
    "
    );
    assert_snapshot!(
        execute_expecting_error(
            &code.replace("$vis", PRIVATE_VISIBILITIES[1]),
            Expect::compile_error(&["function `func` is private"]),
        ),
        @"
    Error: cannot find `func` in `crate::a::b`
       ╭─[ main.rs:3:12 ]
       │
     3 │         b::func();
       │            ──┬─
       │              ╰─── not found
       │
     6 │         fn func() {
       │            ──┬─
       │              ╰─── function `crate::a::b::func` is unavailable due to visibility specifier
    ───╯
    "
    );
    assert_snapshot!(
        execute_expecting_error(
            &code.replace("$vis", PRIVATE_VISIBILITIES[2]),
            Expect::compile_error(&["function `func` is private"]),
        ),
        @"
    Error: cannot find `func` in `crate::a::b`
       ╭─[ main.rs:3:12 ]
       │
     3 │         b::func();
       │            ──┬─
       │              ╰─── not found
       │
     6 │         fn func() {
       │            ──┬─
       │              ╰─── function `crate::a::b::func` is unavailable due to visibility specifier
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
    fn main() {}
    "#;

    assert_snapshot!(
        execute_expecting_error(
            &code.replace("$vis", PRIVATE_VISIBILITIES[0]),
            Expect::compile_error(&["function `func` is private"]),
        ),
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
        execute_expecting_error(
            &code.replace("$vis", PRIVATE_VISIBILITIES[1]),
            Expect::compile_error(&["function `func` is private"]),
        ),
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
        execute_expecting_error(
            &code.replace("$vis", PRIVATE_VISIBILITIES[2]),
            Expect::compile_error(&["function `func` is private"]),
        ),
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
    fn main() {}
    "#;

    assert_snapshot!(
        execute_expecting_error(
            &code.replace("$vis", PRIVATE_VISIBILITIES[0]),
            Expect::compile_error(&["function `func` is private"]),
        ),
        @"
    Error: cannot find `func` in `crate::a::b`
       ╭─[ main.rs:8:11 ]
       │
     8 │ use a::b::func;
       │           ──┬─
       │             ╰─── not found
    ───╯
    "
    );
    assert_snapshot!(
        execute_expecting_error(
            &code.replace("$vis", PRIVATE_VISIBILITIES[1]),
            Expect::compile_error(&["function `func` is private"]),
        ),
        @"
    Error: cannot find `func` in `crate::a::b`
       ╭─[ main.rs:8:11 ]
       │
     8 │ use a::b::func;
       │           ──┬─
       │             ╰─── not found
    ───╯
    "
    );
    assert_snapshot!(
        execute_expecting_error(
            &code.replace("$vis", PRIVATE_VISIBILITIES[2]),
            Expect::compile_error(&["function `func` is private"]),
        ),
        @"
    Error: cannot find `func` in `crate::a::b`
       ╭─[ main.rs:8:11 ]
       │
     8 │ use a::b::func;
       │           ──┬─
       │             ╰─── not found
    ───╯
    "
    );
    assert_eq!(PRIVATE_VISIBILITIES.len(), 3, "update test if changed");
}

// ----- Private: cross-crate (completes private visibility coverage) -----

#[test]
fn private_not_available_in_another_crate() {
    let dep = r#"
        pub mod m {
            fn item() {
                println!("{}", 1);
            }
        }
        "#;
    let main = r#"
        fn main() {
            dep1::m::item();
        }
        "#;
    assert_snapshot!(
        execute_with_dependency_expecting_error(
            dep,
            main,
            Expect::compile_error(&["function `item` is private"],
        )), @"
    Error: cannot find `item` in `dep1::m`
       ╭─[ main.rs:2:14 ]
       │
     2 │     dep1::m::item();
       │              ──┬─
       │                ╰─── not found
       │
       ├─[ dep1/src/lib.rs:2:8 ]
       │
     2 │     fn item() {
       │        ──┬─
       │          ╰─── function `dep1::m::item` is unavailable due to visibility specifier
    ───╯
    ");
}

// ----- pub(crate) -----

#[test]
fn pub_crate_visible_within_crate() {
    // Bundle all in-crate positions in one execution:
    //   - same module    (`m::from_same`)
    //   - child module   (`m::child::from_child`)
    //   - sibling module (`sibling::from_sibling`)
    //   - parent module  (call from crate root via `m::item()`)
    assert_output(
        r#"
        mod m {
            pub(crate) fn item() {
                println!("{}", 1);
            }
            pub fn from_same() {
                item();
            }
            pub mod child {
                pub fn from_child() {
                    super::item();
                }
            }
        }
        mod sibling {
            pub fn from_sibling() {
                crate::m::item();
            }
        }
        fn main() {
            m::from_same();
            m::child::from_child();
            sibling::from_sibling();
            m::item();
        }
        "#,
        "
        1
        1
        1
        1
        ",
    );
}

#[test]
fn pub_crate_not_available_in_another_crate() {
    let dep = r#"
        pub mod m {
            pub(crate) fn item() {
                println!("{}", 1);
            }
        }
        "#;
    let main = r#"
        fn main() {
            dep1::m::item();
        }
        "#;
    assert_snapshot!(
        execute_with_dependency_expecting_error(
            dep,
            main,
            Expect::compile_error(&["function `item` is private"],
        )), @"
    Error: cannot find `item` in `dep1::m`
       ╭─[ main.rs:2:14 ]
       │
     2 │     dep1::m::item();
       │              ──┬─
       │                ╰─── not found
       │
       ├─[ dep1/src/lib.rs:2:19 ]
       │
     2 │     pub(crate) fn item() {
       │                   ──┬─
       │                     ╰─── function `dep1::m::item` is unavailable due to visibility specifier
    ───╯
    ");
}

// ----- pub(super) -----
//
// For `pub(super) fn item` defined in `crate::a::b`, super is `crate::a`. So
// the item is visible in `crate::a` and all of its descendants (including
// siblings of `b` such as `a::other`), but not in the crate root or above.

#[test]
fn pub_super_visible_in_super_and_descendants() {
    // Bundles:
    //   - same module        (`a::b::from_same`)
    //   - child module       (`a::b::c::from_child`)
    //   - parent module (super) (`a::from_super`)
    //   - sibling module (cousin) (`a::other::from_sibling`)
    assert_output(
        r#"
        mod a {
            pub mod b {
                pub(super) fn item() {
                    println!("{}", 1);
                }
                pub fn from_same() {
                    item();
                }
                pub mod c {
                    pub fn from_child() {
                        super::item();
                    }
                }
            }
            pub fn from_super() {
                b::item();
            }
            pub mod other {
                pub fn from_sibling() {
                    super::b::item();
                }
            }
        }
        fn main() {
            a::b::from_same();
            a::b::c::from_child();
            a::from_super();
            a::other::from_sibling();
        }
        "#,
        "
        1
        1
        1
        1
        ",
    );
}

#[test]
fn pub_super_on_impl_item_visible_in_super() {
    // `super` counts modules, not scopes, so an `impl` block in between does not
    // consume it: the method is visible in `crate::a`, not only in `crate::a::b`.
    assert_output(
        r#"
        mod a {
            pub mod b {
                pub struct S;
                impl S {
                    pub(super) fn item(&self) {
                        println!("{}", 1);
                    }
                }
            }
            pub fn from_super() {
                b::S.item();
            }
        }
        fn main() {
            a::from_super();
        }
        "#,
        "1",
    );
}

#[test]
fn pub_super_on_impl_item_not_visible_above_super() {
    assert_error!(
        r#"
        mod a {
            pub mod b {
                pub struct S;
                impl S {
                    pub(super) fn item(&self) {
                        println!("{}", 1);
                    }
                }
            }
        }
        fn main() {
            a::b::S.item();
        }
        "#,
        rustc: "method `item` is private",
        @"
    Error: no method `item` found for struct `crate::a::b::S` in the current scope
        ╭─[ main.rs:12:13 ]
        │
     12 │     a::b::S.item();
        │             ──┬─
        │               ╰─── unresolved name
        │
        ├─[ main.rs:12:13 ]
        │
      5 │             pub(super) fn item(&self) {
        │                           ──┬─
        │                             ╰─── method `item` is unavailable:
        │
     12 │     a::b::S.item();
        │             ──┬─
        │               ╰─── method `item` is private
    ────╯
    "
    );
}

#[test]
fn pub_super_not_visible_above_super() {
    // Item is `pub(super)` in `crate::a::b`, so super is `crate::a`. The crate
    // root sits above super and cannot access it.
    assert_error!(
        r#"
        mod a {
            pub mod b {
                pub(super) fn item() {
                    println!("{}", 1);
                }
            }
        }
        fn main() {
            a::b::item();
        }
        "#,
        rustc: "function `item` is private",
        @"
    Error: cannot find `item` in `crate::a::b`
       ╭─[ main.rs:9:11 ]
       │
     9 │     a::b::item();
       │           ──┬─
       │             ╰─── not found
       │
       ├─[ main.rs:9:11 ]
       │
     3 │         pub(super) fn item() {
       │                       ──┬─
       │                         ╰─── function `crate::a::b::item` is unavailable due to visibility specifier
    ───╯
    "
    );
}

#[test]
fn pub_super_not_available_in_another_crate() {
    let dep = r#"
        pub mod a {
            pub mod b {
                pub(super) fn item() {
                    println!("{}", 1);
                }
            }
        }
        "#;
    let main = r#"
        fn main() {
            dep1::a::b::item();
        }
        "#;
    assert_snapshot!(
        execute_with_dependency_expecting_error(
            dep,
            main,
            Expect::compile_error(&["function `item` is private"],
        )), @"
    Error: cannot find `item` in `dep1::a::b`
       ╭─[ main.rs:2:17 ]
       │
     2 │     dep1::a::b::item();
       │                 ──┬─
       │                   ╰─── not found
       │
       ├─[ dep1/src/lib.rs:3:23 ]
       │
     3 │         pub(super) fn item() {
       │                       ──┬─
       │                         ╰─── function `dep1::a::b::item` is unavailable due to visibility specifier
    ───╯
    ");
}

// ----- pub(in some::module) -----
//
// For `pub(in crate::a) fn item` defined in `crate::a::b::c`, the item is
// visible in `crate::a` and all of its descendants (including siblings of `b`
// such as `a::d`), but not above `a` in the path tree.

#[test]
fn pub_in_module_visible_in_module_and_descendants() {
    // Bundles:
    //   - same module    (`a::b::c::from_same`)
    //   - child module   would be `a::b::c::child` — covered by `from_same`
    //                    via direct call, plus we add an explicit `from_b`
    //                    one level up
    //   - parent (the boundary, `a`) (`a::from_a`)
    //   - sibling of the inner module (`a::d::from_sibling`)
    assert_output(
        r#"
        mod a {
            pub mod b {
                pub mod c {
                    pub(in crate::a) fn item() {
                        println!("{}", 1);
                    }
                    pub fn from_same() {
                        item();
                    }
                }
                pub fn from_b() {
                    c::item();
                }
            }
            pub fn from_a() {
                b::c::item();
            }
            pub mod d {
                pub fn from_sibling() {
                    crate::a::b::c::item();
                }
            }
        }
        fn main() {
            a::b::c::from_same();
            a::b::from_b();
            a::from_a();
            a::d::from_sibling();
        }
        "#,
        "
        1
        1
        1
        1
        ",
    );
}

#[test]
fn pub_in_module_not_visible_above_module() {
    // `pub(in crate::a)` defined in `crate::a::b::c` is invisible to the
    // crate root, which sits above `a`.
    assert_error!(
        r#"
        mod a {
            pub mod b {
                pub mod c {
                    pub(in crate::a) fn item() {
                        println!("{}", 1);
                    }
                }
            }
        }
        fn main() {
            a::b::c::item();
        }
        "#,
        rustc: "function `item` is private",
        @"
    Error: cannot find `item` in `crate::a::b::c`
        ╭─[ main.rs:11:14 ]
        │
     11 │     a::b::c::item();
        │              ──┬─
        │                ╰─── not found
        │
        ├─[ main.rs:11:14 ]
        │
      4 │             pub(in crate::a) fn item() {
        │                                 ──┬─
        │                                   ╰─── function `crate::a::b::c::item` is unavailable due to visibility specifier
    ────╯
    "
    );
}

#[test]
fn pub_in_module_not_available_in_another_crate() {
    let dep = r#"
        pub mod a {
            pub mod b {
                pub mod c {
                    pub(in crate::a) fn item() {
                        println!("{}", 1);
                    }
                }
            }
        }
        "#;
    let main = r#"
        fn main() {
            dep1::a::b::c::item();
        }
        "#;
    assert_snapshot!(
        execute_with_dependency_expecting_error(
            dep,
            main,
            Expect::compile_error(&["function `item` is private"],
        )), @"
    Error: cannot find `item` in `dep1::a::b::c`
       ╭─[ main.rs:2:20 ]
       │
     2 │     dep1::a::b::c::item();
       │                    ──┬─
       │                      ╰─── not found
       │
       ├─[ dep1/src/lib.rs:4:33 ]
       │
     4 │             pub(in crate::a) fn item() {
       │                                 ──┬─
       │                                   ╰─── function `dep1::a::b::c::item` is unavailable due to visibility specifier
    ───╯
    ");
}

#[test]
fn private_field_not_accessible_outside_module() {
    assert_error!(
        r#"
        mod m {
            pub struct S(u32);

            pub fn make() -> S {
                S(1)
            }
        }

        fn main() {
            let s = m::make();
            println!("{}", s.0);
        }
        "#,
        rustc: "field `0` of struct `S` is private",
        @r#"
    Error: field `0` of struct `crate::m::S` is private
        ╭─[ main.rs:11:20 ]
        │
     11 │     println!("{}", s.0);
        │                    ┬
        │                    ╰── private field
    ────╯
    "#
    );
}

#[test]
fn private_field_accessible_inside_module() {
    assert_output(
        r#"
        mod m {
            pub struct S(u32);

            pub fn make() -> S {
                S(1)
            }

            pub fn read(s: &S) -> u32 {
                s.0
            }
        }

        fn main() {
            let s = m::make();
            println!("{}", m::read(&s));
        }
        "#,
        "
        1
        ",
    );
}
