use insta::assert_snapshot;

use crate::{
    assert_error,
    runner::{assert_output, execute, execute_expecting_error, strip_code_block},
    rustc::Expect,
};

#[test]
fn simple_import() {
    assert_output(
        r#"
        pub use foo::bar;
        mod foo {
            pub fn bar(value: u32) {
                println!("{}", value);
            }
        }

        fn main() {
            bar(1);
        }
        "#,
        "1",
    );
}

#[test]
fn import_disallows_private() {
    assert_error!(
        r#"
        pub use foo::bar;
        mod foo {
            fn bar(value: u32) {
                println!("{}", value);
            }
        }

        fn main() {
            bar(1);
        }
        "#,
        rustc: "function `bar` is private",
        @"
    Error: cannot find `bar` in `crate::foo`
       ╭─[ main.rs:1:14 ]
       │
     1 │ pub use foo::bar;
       │              ─┬─
       │               ╰─── not found
    ───╯
    "
    );
}

#[test]
fn import_as() {
    assert_eq!(
        execute(
            r#"
            pub use foo as bar;
            pub fn foo(value: u32) {
                println!("{}", value);
            }

            fn main() {
                bar(1);
            }
            "#,
        ),
        strip_code_block(r#"1"#)
    );

    assert_eq!(
        execute(
            r#"
            pub use crate::foo as bar;
            pub fn foo(value: u32) {
                println!("{}", value);
            }

            fn main() {
                bar(1);
            }
            "#,
        ),
        strip_code_block(r#"1"#)
    );
}

#[test]
fn invalid_recursive_import() {
    assert_error!(
        r#"
        pub mod foo {
            pub use super::bar::something;
        }
        pub mod bar {
            pub use super::foo::something;
        }

        fn main() {
        }
        "#,
        rustc: "unresolved import `super::foo::something`",
        @"
    Error: 2 issues encountered during import resolution
       ╭─[ main.rs:2:25 ]
       │
     2 │     pub use super::bar::something;
       │                         ────┬────
       │                             ╰────── cannot find `something` in `crate::bar`
       │
     5 │     pub use super::foo::something;
       │                         ────┬────
       │                             ╰────── cannot find `something` in `crate::foo`
    ───╯
    "
    );
}

#[test]
fn underscore_imports() {
    assert_output(
        r#"
        pub mod m {
            pub trait A {}
            pub trait B {}
        }
        pub use m::A as _;
        pub use m::B as _;
        fn main() {
            println!("{}", 1);
        }
        "#,
        "1",
    );
}

#[test]
fn useless_underscore_imports() {
    assert_output(
        r#"
        pub mod m {
            pub struct A {}
            pub struct B {}
        }
        pub use m::A as _;
        pub use m::B as _;
        fn main() {
            println!("{}", 1);
        }
        "#,
        "1",
    );
}

#[test]
#[ignore = "not implemented yet"]
fn underscore_import_brings_trait_into_scope() {
    assert_snapshot!(execute_expecting_error(
            r#"
            struct A {}
            pub mod m {
                pub trait B {
                    fn foo(&self);
                }
                impl B for super::A {
                    fn foo(self) {
                        println!("{}", 1);
                    }
                }
            }
            fn main() {
                let a = A{};
                a.foo();
            }
            "#,
            Expect::errors(&["no method named `foo` found"]),
        ),
        @"
        There should be an error
    "
    );

    assert_eq!(
        execute(
            r#"
            struct A {}
            pub mod m {
                pub trait B {
                    fn foo(&self);
                }
                impl B for super::A {
                    fn foo(self) {
                        println!("{}", 1);
                    }
                }
            }
            pub use m::B as _;
            fn main() {
                let a = A{};
                a.foo();
            }
            "#,
        ),
        "1"
    );
}

#[test]
fn complex_import() {
    assert_output(
        r#"
        pub mod foo {
            pub fn baz(value: u32) {
                println!("{}", value);
            }
        }
        pub mod bar {
            pub use super::foo;
        }
        pub use bar::foo::baz;

        fn main() {
            baz(1);
        }
        "#,
        "1",
    );
}

#[test]
fn import_type_and_value_same_name() {
    assert_output(
        r#"
        mod mod1 {
        }
        mod mod2 {
            pub fn mod1() {}
        }
        mod mod3 {
            use crate::mod1;
            use crate::mod2::mod1;
        }
        fn main() {
            println!("{}", 1);
        }
        "#,
        "1",
    );
}

#[test]
fn visible_value_invisible_type_import_does_not_conflict_with_other() {
    assert_output(
        r#"
        pub mod m {
            mod a {}
            pub fn a() {}
        }

        use m::a;

        struct a {}

        fn main() {
            a();
            println!("{}", 1);
        }
        "#,
        "1",
    );
}

#[test]
fn value_and_type_import_conflicts_with_other_in_submodule() {
    assert_error!(
        r#"
        pub mod m {
            mod a {}
            pub fn a() {}

            mod m2 {
                use crate::m::a;
                struct a {}
            }
        }

        fn main() {
        }
        "#,
        rustc: "the name `a` is defined multiple times",
        @"
    Error: the name `a` is defined multiple times
       ╭─[ main.rs:6:23 ]
       │
     7 │         struct a {}
       │                ┬
       │                ╰── previous definition of `a` here
       │
       ├─[ main.rs:6:23 ]
       │
     6 │         use crate::m::a;
       │                       ┬
       │                       ╰── `a` redefined here
    ───╯
    "
    );
}

#[test]
fn value_and_type_import_conflicts_with_other() {
    assert_error!(
        r#"
        pub mod m {
            pub mod a {}
            pub fn a() {}
        }

        use m::a;

        struct a {}

        fn main() {
            a();
        }
        "#,
        rustc: "the name `a` is defined multiple times",
        @"
    Error: the name `a` is defined multiple times
       ╭─[ main.rs:6:8 ]
       │
     8 │ struct a {}
       │        ┬
       │        ╰── previous definition of `a` here
       │
       ├─[ main.rs:6:8 ]
       │
     6 │ use m::a;
       │        ┬
       │        ╰── `a` redefined here
    ───╯
    "
    );
}

#[test]
fn import_final_self() {
    assert_output(
        r#"
        mod foo {
            pub mod foo2 {
                pub fn bar(value: u32) {
                    println!("{}", value);
                }
            }
        }

        use foo::foo2::{self, bar};

        fn main() {
            bar(1);
            foo2::bar(2);
        }
        "#,
        "
        1
        2
        ",
    );
}

#[test]
fn import_final_self_rename() {
    assert_output(
        r#"
        mod foo {
            pub mod foo2 {
                pub fn bar(value: u32) {
                    println!("{}", value);
                }
            }
        }

        use foo::foo2::{self as foo3, bar};

        fn main() {
            bar(1);
            foo3::bar(2);
        }
        "#,
        "
        1
        2
        ",
    );
}

#[test]
fn import_self() {
    assert_error!(
        r#"
        use self;

        fn main() {
        }
        "#,
        rustc: "imports need to be explicitly named",
        @"
    Error: imports need to be explicitly named
       ╭─[ main.rs:1:5 ]
       │
     1 │ use self;
       │     ──┬─
       │       ╰─── unnamed import
    ───╯
    "
    );
}

#[test]
fn import_group_self() {
    assert_error!(
        r#"
        use {self};

        fn main() {
        }
        "#,
        rustc: "imports need to be explicitly named",
        @"
    Error: imports need to be explicitly named
       ╭─[ main.rs:1:6 ]
       │
     1 │ use {self};
       │      ──┬─
       │        ╰─── unnamed import
    ───╯
    "
    );
}

#[test]
fn import_colon_crate() {
    assert_error!(
        r#"
        use ::crate;

        fn main() {
        }
        "#,
        rustc: "`crate` in paths can only be used in start position",
        @"
    Error: global paths cannot start with `crate`
       ╭─[ main.rs:1:7 ]
       │
     1 │ use ::crate;
       │       ──┬──
       │         ╰──── invalid path
    ───╯
    "
    );
}

#[test]
fn import_colon_self() {
    assert_error!(
        r#"
        use ::self;

        fn main() {
        }
        "#,
        rustc: "extern prelude cannot be imported",
        @"
    Error: imports need to be explicitly named
       ╭─[ main.rs:1:7 ]
       │
     1 │ use ::self;
       │       ──┬─
       │         ╰─── unnamed import
    ───╯
    "
    );
}

#[test]
fn import_colon_group_self() {
    assert_error!(
        r#"
        use ::{self};

        fn main() {
        }
        "#,
        rustc: "extern prelude cannot be imported",
        @"
    Error: imports need to be explicitly named
       ╭─[ main.rs:1:8 ]
       │
     1 │ use ::{self};
       │        ──┬─
       │          ╰─── unnamed import
    ───╯
    "
    );
}

#[test]
fn import_colon_group_self_rename() {
    assert_error!(
        r#"
        use ::{self as x};

        fn main() {
        }
        "#,
        rustc: "extern prelude cannot be imported",
        @"
    Error: extern prelude cannot be imported
       ╭─[ main.rs:1:8 ]
       │
     1 │ use ::{self as x};
       │        ────┬────
       │            ╰────── extern prelude import
    ───╯
    "
    );
}

#[test]
fn import_colon_group_self_underscore() {
    assert_error!(
        r#"
        use ::{self as _};

        fn main() {
        }
        "#,
        rustc: "extern prelude cannot be imported",
        @"
    Error: extern prelude cannot be imported
       ╭─[ main.rs:1:8 ]
       │
     1 │ use ::{self as _};
       │        ────┬────
       │            ╰────── extern prelude import
    ───╯
    "
    );
}

#[test]
fn import_colon_start() {
    assert_error!(
        r#"
        use ::*;

        fn main() {
        }
        "#,
        rustc: "cannot glob-import all possible crates",
        @"
    Error: cannot glob-import all possible crates
       ╭─[ main.rs:1:7 ]
       │
     1 │ use ::*;
       │       ┬
       │       ╰── glob import from extern prelude
    ───╯
    "
    );
}

#[test]
fn import_module_self_no_group() {
    assert_error!(
        r#"
        use foo::self;

        mod foo {}

        fn main() {

        }
        "#,
        rustc: "`self` imports are only allowed within a { } list",
        @"
    Error: imports need to be explicitly named
       ╭─[ main.rs:1:10 ]
       │
     1 │ use foo::self;
       │          ──┬─
       │            ╰─── unnamed import
    ───╯
    "
    );
}

#[test]
fn import_as_crate() {
    assert_error!(
        r#"
        use foo as crate;

        mod foo {}

        fn main() {

        }
        "#,
        rustc: "expected identifier, found keyword `crate`",
        @"
    Error: expected identifier or underscore
       ╭─[ main.rs:1:12 ]
       │
     1 │ use foo as crate;
       │            ──┬──
       │              ╰──── invalid syntax
    ───╯
    "
    );
}

#[test]
fn import_as_self() {
    assert_error!(
        r#"
        use foo as self;

        mod foo {}

        fn main() {

        }
        "#,
        rustc: "expected identifier, found keyword `self`",
        @"
    Error: expected identifier or underscore
       ╭─[ main.rs:1:12 ]
       │
     1 │ use foo as self;
       │            ──┬─
       │              ╰─── invalid syntax
    ───╯
    "
    );
}

#[test]
#[expect(non_snake_case)]
fn import_as_Self() {
    assert_error!(
        r#"
        use foo as Self;

        mod foo {}

        fn main() {

        }
        "#,
        rustc: "expected identifier, found keyword `Self`",
        @"
    Error: expected identifier or underscore
       ╭─[ main.rs:1:12 ]
       │
     1 │ use foo as Self;
       │            ──┬─
       │              ╰─── invalid syntax
    ───╯
    "
    );
}

#[test]
fn import_as_super() {
    assert_error!(
        r#"
        use foo as super;

        mod foo {}

        fn main() {

        }
        "#,
        rustc: "expected identifier, found keyword `super`",
        @"
    Error: expected identifier or underscore
       ╭─[ main.rs:1:12 ]
       │
     1 │ use foo as super;
       │            ──┬──
       │              ╰──── invalid syntax
    ───╯
    "
    );
}

#[test]
fn import_self_only_imports_type_namespace() {
    assert_error!(
        r#"
        mod bar {
            pub mod foo {}
            pub fn foo() {}
        }

        // This only imports the module `foo`. The function `foo` lives in
        // the value namespace and is not imported.
        use bar::foo::{self};

        fn main() {
            foo();
        }
        "#,
        rustc: "expected function, found module `foo`",
        @"
    Error: cannot find `foo` in current scope
        ╭─[ main.rs:11:5 ]
        │
     11 │     foo();
        │     ─┬─
        │      ╰─── not found
    ────╯
    "
    );
}

#[test]
fn glob_import() {
    assert_output(
        r#"
        pub use foo::*;
        mod foo {
            pub fn bar(value: u32) {
                println!("{}", value);
            }
        }

        fn main() {
            bar(1);
        }
        "#,
        "1",
    );
}

#[test]
fn glob_import_shadowed_by_other() {
    assert_output(
        r#"
        mod foo {
            pub fn bar() {
                println!("{}", 1);
            }
        }

        pub fn bar() {
            println!("{}", 2);
        }

        pub use foo::*;

        fn main() {
            bar();
        }
        "#,
        "2",
    );
}

#[test]
fn glob_import_non_ambiguous_duplicate() {
    assert_output(
        r#"
        mod a {
            pub fn x() {
                println!("{}", 1);
            }
        }
        mod b {
            pub use crate::a::x;
        }
        use a::*;
        use b::*;
        fn main() {
            x();
        }
        "#,
        "1",
    );
}

#[test]
fn ambiguous_glob_import() {
    assert_error!(
        r#"
        mod a {
            pub fn x() {
                println!("{}", 1);
            }
        }
        mod b {
            pub fn x() {
                println!("{}", 1);
            }
        }
        use a::*;
        use b::*;
        fn main() {
            x();
        }
        "#,
        rustc: "`x` is ambiguous",
        @"
    Error: ambiguous glob import
        ╭─[ main.rs:14:5 ]
        │
     14 │     x();
        │     ┬
        │     ╰── ambiguous because of multiple glob imports of a name in the same module
        │
        ├─[ main.rs:14:5 ]
        │
     11 │ use a::*;
        │        ┬
        │        ╰── import of function `crate::a::x` here
     12 │ use b::*;
        │        ┬
        │        ╰── import of function `crate::b::x` here
    ────╯
    "
    );
}

#[test]
fn glob_import_unresolved_name() {
    assert_error!(
        r#"
        mod a {
            pub fn x() {
                println!("{}", 1);
            }
        }
        use a::*;
        fn main() {
            y();
        }
        "#,
        rustc: "cannot find function `y` in this scope",
        @"
    Error: cannot find `y` in current scope
       ╭─[ main.rs:8:5 ]
       │
     8 │     y();
       │     ┬
       │     ╰── not found
    ───╯
    "
    );
}

#[test]
fn glob_import_disallows_rename() {
    assert_error!(
        r#"
        mod a {
            pub fn x() {
                println!("{}", 1);
            }
        }
        use a::* as y;
        fn main() {
            y();
        }
        "#,
        rustc: "expected `;`",
        @"
    Error: expected `;`
       ╭─[ main.rs:6:10 ]
       │
     6 │ use a::* as y;
       │          ─┬
       │           ╰── invalid syntax
    ───╯
    "
    );
}

#[test]
fn disallows_self_glob_import() {
    assert_error!(
        r#"
        mod a {
            use self::*;
            pub struct S {}
        }
        fn main() {
            use a::a::S;
        }
        "#,
        rustc: "cannot glob-import a module into itself",
        @"
    Error: cannot glob-import a module into itself
       ╭─[ main.rs:2:9 ]
       │
     2 │     use self::*;
       │         ──┬─
       │           ╰─── cannot glob-import a module into itself
    ───╯
    "
    );
}

#[test]
fn disallows_self_glob_import_through_absolute_name() {
    assert_error!(
        r#"
        mod a {
            use crate::a::*;
            pub struct S {}
        }
        fn main() {
            use a::a::S;
        }
        "#,
        rustc: "cannot glob-import a module into itself",
        @"
    Error: cannot glob-import a module into itself
       ╭─[ main.rs:2:16 ]
       │
     2 │     use crate::a::*;
       │                ┬
       │                ╰── cannot glob-import a module into itself
    ───╯
    "
    );
}

#[test]
fn chain_glob_import() {
    assert_output(
        r#"
        mod a {
            #[derive(Debug)]
            pub struct S {}
        }
        mod b {
            pub use crate::a::*;
        }
        fn main() {
            println!("{:?}", b::S {});
        }
        "#,
        "S",
    );
}

#[test]
fn circular_glob_imports() {
    // Taken from the "One Language, Two IDE Engines" talk by Lukas Wirth & Vlad Beskrovny
    assert_output(
        r#"
        fn main() {
            bar::blue();
            println!("{}", 1);
        }

        pub mod foo {
            pub use super::bar::*;
            pub use red as blue;
        }

        pub mod bar {
            pub use super::foo::*;

            pub fn red() {}
        }
        "#,
        "1",
    );
}
