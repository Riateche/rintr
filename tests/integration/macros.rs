//! Tests for macro item declarations and macro imports.
//!
//! Note: calling macros is not supported yet — these tests only exercise
//! definition + import (name resolution).

use crate::{assert_error, runner::assert_output};

// =========================================================================
// Nightly `macro` items (`[pub] macro name { ... }`)
//
// Nightly macros are namespaced like any other item: they're accessible via
// their module path and obey the usual visibility rules.
// =========================================================================

#[test]
fn pub_nightly_macro_imported_with_use() {
    // `pub macro` is visible outside its defining module via its module path.
    assert_output(
        r#"
        #![feature(decl_macro)]
        mod m {
            pub macro foo() {}
        }
        use m::foo;
        fn main() {
            println!("{}", 1);
        }
        "#,
        "1",
    );
}

#[test]
fn pub_nightly_macro_re_exported_with_pub_use() {
    // The use statement's visibility modifier promotes the import so that
    // downstream modules can pull it from the re-exporter.
    assert_output(
        r#"
        #![feature(decl_macro)]
        mod m {
            pub macro foo() {}
        }
        mod n {
            pub use crate::m::foo;
        }
        use n::foo;
        fn main() {
            println!("{}", 1);
        }
        "#,
        "1",
    );
}

#[test]
fn pub_nightly_macro_imported_with_pub_crate_use() {
    // `pub(crate) use` lets unrelated modules inside the same crate pick the
    // re-exported macro up.
    assert_output(
        r#"
        #![feature(decl_macro)]
        mod m {
            pub macro foo() {}
        }
        mod n {
            pub(crate) use crate::m::foo;
        }
        mod o {
            use crate::n::foo;
        }
        fn main() {
            println!("{}", 1);
        }
        "#,
        "1",
    );
}

#[test]
fn private_nightly_macro_not_importable_from_outside() {
    // No `pub` on the `macro` item — private to its defining module.
    assert_error!(
        r#"
        #![feature(decl_macro)]
        mod m {
            macro foo() {}
        }
        use m::foo;
        fn main() {}
        "#,
        rustc: "macro `foo` is private",
        @"
    Error: cannot find `foo` in `crate::m`
       ╭─[ main.rs:5:8 ]
       │
     5 │ use m::foo;
       │        ─┬─
       │         ╰─── not found
    ───╯
    "
    );
}

#[test]
fn private_use_of_nightly_macro_not_visible_from_other_modules() {
    // The use statement itself has no `pub`, so the re-export is invisible
    // outside the re-exporting module.
    assert_error!(
        r#"
        #![feature(decl_macro)]
        mod m {
            pub macro foo() {}
        }
        mod n {
            use crate::m::foo;
        }
        mod o {
            use crate::n::foo;
        }
        fn main() {}
        "#,
        rustc: "macro import `foo` is private",
        @"
    Error: cannot find `foo` in `crate::n`
       ╭─[ main.rs:9:19 ]
       │
     9 │     use crate::n::foo;
       │                   ─┬─
       │                    ╰─── not found
    ───╯
    "
    );
}

// =========================================================================
// `macro_rules!` items
//
// Without `#[macro_export]` they're private to the defining module.
// With `#[macro_export]` they additionally appear at the crate root — but
// *not* at the defining module path.
// =========================================================================

#[test]
fn macro_rules_with_macro_export_visible_at_crate_root() {
    // `#[macro_export]` already registers the macro at the crate root, so the
    // `use` lives elsewhere and pulls it via the crate-root path.
    assert_output(
        r#"
        mod m {
            #[macro_export]
            macro_rules! foo {
                () => {};
            }
        }
        mod n {
            use crate::foo;
        }
        fn main() {
            println!("{}", 1);
        }
        "#,
        "1",
    );
}

#[test]
fn macro_rules_with_macro_export_imported_in_another_module() {
    // Define the macro in `definition` and successfully `use` it from an
    // unrelated module `importer` via the crate-root path that
    // `#[macro_export]` exposes.
    assert_output(
        r#"
        mod definition {
            #[macro_export]
            macro_rules! shared {
                () => {};
            }
        }
        mod importer {
            use crate::shared;
        }
        fn main() {
            println!("{}", 1);
        }
        "#,
        "1",
    );
}

#[test]
fn macro_rules_with_macro_export_can_be_re_exported() {
    // Re-export via `pub use` from another module, then consume the re-export.
    assert_output(
        r#"
        mod m {
            #[macro_export]
            macro_rules! foo {
                () => {};
            }
        }
        mod n {
            pub use crate::foo;
        }
        mod o {
            use crate::n::foo;
        }
        fn main() {
            println!("{}", 1);
        }
        "#,
        "1",
    );
}

#[test]
fn macro_rules_without_macro_export_not_importable_from_outside() {
    assert_error!(
        r#"
        mod m {
            macro_rules! foo {
                () => {};
            }
        }
        use m::foo;
        fn main() {}
        "#,
        rustc: "unresolved import `m::foo`",
        @"
    Error: cannot find `foo` in `crate::m`
       ╭─[ main.rs:6:8 ]
       │
     6 │ use m::foo;
       │        ─┬─
       │         ╰─── not found
    ───╯
    "
    );
}

#[test]
fn macro_rules_with_macro_export_not_importable_via_defining_module() {
    // Even with `#[macro_export]`, the macro is not accessible via its
    // defining module's path. The crate root is the only public entry point.
    assert_error!(
        r#"
        mod m {
            #[macro_export]
            macro_rules! foo {
                () => {};
            }
        }
        use m::foo;
        fn main() {}
        "#,
        rustc: "unresolved import `m::foo`",
        @"
    Error: cannot find `foo` in `crate::m`
       ╭─[ main.rs:7:8 ]
       │
     7 │ use m::foo;
       │        ─┬─
       │         ╰─── not found
    ───╯
    "
    );
}

#[test]
fn macro_rules_import() {
    // Importing a `macro_rules!` item into another module.
    assert_output(
        r#"
        mod m {
            #[macro_export]
            macro_rules! foo {
                () => {};
            }
        }
        mod n {
            use crate::foo;
        }
        fn main() {
            println!("{}", 1);
        }
        "#,
        "1",
    );
}

#[test]
fn macro_rules_self_import_does_not_conflict() {
    // Importing a `macro_rules!` item back into the same scope where it was
    // defined must not produce a duplicate-name error.
    assert_output(
        r#"
        mod m {
            #[macro_export]
            macro_rules! foo {
                () => {};
            }
            pub use crate::foo;
        }
        fn main() {
            println!("{}", 1);
        }
        "#,
        "1",
    );
}
