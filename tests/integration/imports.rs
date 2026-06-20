use insta::assert_snapshot;

use crate::runner::{execute, execute_expecting_error, strip_code_block};

#[test]
fn simple_import() {
    assert_eq!(
        execute(
            r#"
            pub use foo::bar;
            mod foo {
                pub fn bar(value: u32) {
                    println!("{}", value);
                }
            }

            fn main() {
                bar(1_u32);
            }
            "#,
        ),
        strip_code_block(r#"1"#)
    );
}

#[test]
fn import_disallows_private() {
    assert_snapshot!(execute_expecting_error(
            r#"
            pub use foo::bar;
            mod foo {
                fn bar(value: u32) {
                    println!("{}", value);
                }
            }

            fn main() {
                bar(1_u32);
            }
            "#,
        ),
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
            fn foo(value: u32) {
                println!("{}", value);
            }

            fn main() {
                bar(1_u32);
            }
            "#,
        ),
        strip_code_block(r#"1"#)
    );

    assert_eq!(
        execute(
            r#"
            pub use crate::foo as bar;
            fn foo(value: u32) {
                println!("{}", value);
            }

            fn main() {
                bar(1_u32);
            }
            "#,
        ),
        strip_code_block(r#"1"#)
    );
}

#[test]
fn invalid_recursive_import() {
    assert_snapshot!(execute_expecting_error(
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
        ),
        @"
    Error: cannot find `something` in `crate::foo`
       ╭─[ main.rs:5:25 ]
       │
     5 │     pub use super::foo::something;
       │                         ────┬────
       │                             ╰────── not found
    ───╯
    "
    );
}

#[test]
#[ignore = "underscore imports are not supported yet"]
fn underscore_imports() {
    assert_eq!(
        execute(
            r#"
            pub mod m {
                pub trait A {}
                pub trait B {}
            }
            pub use m::A as _;
            pub use m::B as _;
            fn main() {}
            "#,
        ),
        ""
    );
}

#[test]
fn useless_underscore_imports() {
    assert_eq!(
        execute(
            r#"
            pub mod m {
                pub struct A {}
                pub struct B {}
            }
            pub use m::A as _;
            pub use m::B as _;
            fn main() {}
            "#,
        ),
        ""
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
                        println!("{}", 1_u32);
                    }
                }
            }
            fn main() {
                let a = A{};
                a.foo();
            }
            "#,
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
                        println!("{}", 1_u32);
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
        "1\n"
    );
}

#[test]
fn complex_import() {
    assert_eq!(
        execute(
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
                baz(1_u32);
            }
            "#,
        ),
        strip_code_block(r#"1"#)
    );
}

#[test]
#[ignore = "we're not there yet"]
fn name_resolution_test() {
    // Taken from the "One Language, Two IDE Engines" talk by Lukas Wirth & Vlad Beskrovny
    assert_eq!(
        execute(
            r#"
            fn main() {
                bar::blue();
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
        ),
        ""
    );
}

#[test]
fn import_type_and_value_same_name() {
    assert_eq!(
        execute(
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
            }
            "#,
        ),
        ""
    );
}

#[test]
fn visible_value_invisible_type_import_does_not_conflict_with_other() {
    assert_eq!(
        execute(
            r#"
            pub mod m {
                mod a {}
                pub fn a() {}
            }

            use m::a;

            struct a {}

            fn main() {
                a();
            }
            "#,
        ),
        ""
    );
}

#[test]
fn value_and_type_import_conflicts_with_other_in_submodule() {
    assert_snapshot!(execute_expecting_error(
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
        ),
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
    assert_snapshot!(execute_expecting_error(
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
        ),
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
