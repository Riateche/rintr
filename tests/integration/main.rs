#![allow(clippy::print_stdout)]
#![recursion_limit = "256"]

use insta::assert_snapshot;

mod alloc;
mod arrays;
mod assert;
mod assignments;
mod binding_modes;
mod bool;
mod borrow_check;
mod boxed;
mod builtins;
mod casts;
mod closures;
mod const_generics;
mod control_flow;
mod core_tests;
mod crates;
mod deref;
mod derive;
mod drop;
mod enum_;
mod error;
mod expressions;
mod floats;
mod format_args;
mod functions;
mod generics;
mod imports;
mod index;
mod integers;
mod intrinsics;
mod layout;
mod lifetimes;
mod literals;
mod loops;
mod lowering;
mod macros;
mod matching;
mod methods;
mod mutability;
mod nested_items;
mod niche;
mod operators;
mod option;
mod paths;
mod plus;
mod println;
mod promotion;
mod ranges;
mod references;
mod repr;
mod runner;
mod rustc;
mod scopes;
mod self_type;
mod slice_patterns;
mod slices;
mod stack;
mod statics;
mod str;
mod structs;
mod tests;
mod token_error;
mod track_caller;
mod trait_objects;
mod traits;
mod try_operator;
mod tuples;
mod type_alias;
mod type_inference;
mod unions;
mod unsafety;
mod visibility;

#[test]
fn main_with_arguments() {
    assert_error!(
        r#"
        fn main(x: u32) {
            println!("{}", 1);
        }
        "#,
        rustc: "`main` function has wrong type",
        @"
    Error: `main` function cannot have arguments
       ╭─[ main.rs:1:9 ]
       │
     1 │ fn main(x: u32) {
       │         ───┬──
       │            ╰──── not allowed
    ───╯
    "
    );
}

#[test]
fn no_main() {
    assert_error!(
        r#"
        fn not_main(x: u32) {
            println!("{}", 1);
        }
        "#,
        rustc: "`main` function not found in crate `main`",
        @"Error: no main function"
    );
}

#[test]
fn main_disallows_track_caller() {
    assert_error!(
        r#"
        #[track_caller]
        fn main() {
            println!("{}", 1);
        }
        "#,
        @"
    Error: `main` function is not allowed to be `#[track_caller]`
       ╭─[ main.rs:2:4 ]
       │
     2 │ fn main() {
       │    ──┬─
       │      ╰─── not allowed
    ───╯
    "
    );
}

#[test]
fn main_wrong_output() {
    assert_error!(
        r#"
        fn main() -> bool {
            true
        }
        "#,
        rustc: "`main` has invalid return type `bool`",
        @"
    Error: unsupported non-unit return type
       ╭─[ main.rs:1:14 ]
       │
     1 │ fn main() -> bool {
       │              ──┬─
       │                ╰─── unsupported
    ───╯
    "
    );
}
