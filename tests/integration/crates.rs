use {
    crate::{
        error::with_thread_local_config_for_test,
        runner::{
            init, stdout, strip_code_block, unique_main_package_id, unique_package_id,
            with_large_stack,
        },
        rustc::{self, Expect, Project},
    },
    insta::assert_snapshot,
    proc_macro2::Span,
    rintr::{ALLOC_PACKAGE_ID, CORE_PACKAGE_ID, ExecutionOptions, PackageConfig},
    std::sync::mpsc,
    syn::Ident,
};

#[track_caller]
fn execute_with_dependency(dep_source: &str, main_source: &str) -> anyhow::Result<String> {
    with_large_stack(|| execute_with_dependency_inner(dep_source, main_source))
}

/// The cargo project `rustc` is given for a main crate and its dependency.
fn project(dep_source: &str, main_source: &str) -> Project {
    Project {
        dep1: Some(strip_code_block(dep_source)),
        ..Project::new(&strip_code_block(main_source))
    }
}

/// Both crates, for a failure message.
fn describe(dep_source: &str, main_source: &str) -> String {
    format!(
        "// dep1/src/lib.rs\n{}\n// main.rs\n{}",
        strip_code_block(dep_source),
        strip_code_block(main_source)
    )
}

fn execute_with_dependency_inner(dep_source: &str, main_source: &str) -> anyhow::Result<String> {
    let interpreter = init(false);
    let (stdout_sender, stdout_receiver) = mpsc::sync_channel(1000);

    let dep1 = unique_package_id("dep1");
    let package_id = unique_main_package_id();

    let core_dependency_config = interpreter.package_as_dependency_config(&CORE_PACKAGE_ID)?;
    let alloc_dependency_config = interpreter
        .package_as_dependency_config(&ALLOC_PACKAGE_ID)?
        .without_extern_prelude();
    interpreter.load_package(
        PackageConfig {
            package_id: dep1.clone(),
            crate_name: Ident::new(dep1.display(), Span::call_site()),
            overflow_checks: false,
            test: false,
            dependencies: [
                ("core".to_owned(), core_dependency_config.clone()),
                ("alloc".to_owned(), alloc_dependency_config.clone()),
            ]
            .into_iter()
            .collect(),
        },
        "dep1/src/lib.rs",
        &strip_code_block(dep_source),
        false,
    )?;

    let dep1_config = interpreter.package_as_dependency_config(&dep1)?;

    interpreter.load_package(
        PackageConfig {
            package_id: package_id.clone(),
            crate_name: Ident::new(package_id.display(), Span::call_site()),
            overflow_checks: false,
            test: false,
            dependencies: [
                ("core".to_owned(), core_dependency_config),
                ("alloc".to_owned(), alloc_dependency_config),
                ("dep1".to_owned(), dep1_config),
            ]
            .into_iter()
            .collect(),
        },
        "main.rs",
        &strip_code_block(main_source),
        false,
    )?;

    interpreter.execute_entry_point(
        &package_id,
        &ExecutionOptions {
            stdout_sender: Some(stdout_sender),
            ..ExecutionOptions::default()
        },
    )?;
    Ok(stdout(stdout_receiver))
}

#[track_caller]
fn expect_output_with_dependency(dep_source: &str, main_source: &str, expected: &str) {
    let rustc = rustc::spawn(project(dep_source, main_source));
    let actual = execute_with_dependency(dep_source, main_source).expect("execution failed");
    let expected = strip_code_block(expected);
    if actual != expected {
        let dep_source = strip_code_block(dep_source);
        let main_source = strip_code_block(main_source);
        panic!(
            "output mismatch!\n\
            ---[ Dependency crate code ]---\n\
            {dep_source}\n\
            ---[ Main crate code ]---\n\
            {main_source}\n\
            ---[ Expected ]---\n\
            {expected}\n\
            ---[ Actual ]---\n\
            {actual}\n\
            ----------"
        );
    }
    if let Some(rustc) = rustc.wait_single() {
        rustc.check_output(&describe(dep_source, main_source), &expected);
    }
}

/// Run a main crate with its dependency, which has to fail, and return the error. `rustc`
/// has to treat the two as `expect` says.
#[track_caller]
pub fn execute_with_dependency_expecting_error(
    dep_source: &str,
    main_source: &str,
    expect: Expect,
) -> String {
    let rustc = rustc::spawn_expecting(project(dep_source, main_source), &expect);
    match execute_with_dependency(dep_source, main_source) {
        Ok(stdout) => panic!(
            "expected failure, but execute was successful\n\
            ----------\n\
            dependency code:\n{dep_source}\n\n\
            ----------\n\
            main crate code:\n{main_source}\n\n\
            ----------\n\
            stdout:\n{stdout}"
        ),
        Err(err) => {
            println!("err: {err:?}");
            let error = with_thread_local_config_for_test(|| err.to_string());
            if let Some(rustc) = rustc.wait_single() {
                rustc.check_expect(&describe(dep_source, main_source), &expect, &error);
            }
            error
        }
    }
}

#[test]
fn dependency_by_path() {
    expect_output_with_dependency(
        r#"
        pub fn fn1() {
            println!("{}", 42);
        }
        "#,
        r#"
        fn main() {
            dep1::fn1();
        }
        "#,
        "42",
    );
}

#[test]
fn dependency_by_path_with_leading_colon() {
    expect_output_with_dependency(
        r#"
        pub fn fn1() {
            println!("{}", 42);
        }
        "#,
        r#"
        fn main() {
            ::dep1::fn1();
        }
        "#,
        "42",
    );
}

#[test]
fn use_dependency() {
    expect_output_with_dependency(
        r#"
        pub fn fn1() {
            println!("{}", 42);
        }
        "#,
        r#"
        use dep1::fn1;

        fn main() {
            fn1();
        }
        "#,
        "42",
    );
}

#[test]
fn leading_colon_unknown_crate() {
    assert_snapshot!(
        execute_with_dependency_expecting_error(
            r#"
            pub fn fn1() {
                println!("{}", 42);
            }
            "#,
            r#"
            fn main() {
                ::dep2::fn1();
            }
            "#,
            Expect::errors(&["could not find `dep2` in the list of imported crates"]),
        ), @"
    Error: could not find `dep2` in the list of imported crates
       ╭─[ main.rs:2:7 ]
       │
     2 │     ::dep2::fn1();
       │       ──┬─
       │         ╰─── not found
    ───╯
    "
    );
}

#[test]
fn dependency_has_separate_scope() {
    assert_snapshot!(
        execute_with_dependency_expecting_error(
            r#"
            pub fn fn1() {
                println!("{}", 42);
            }
            "#,
            r#"
            fn main() {
                fn1();
            }
            "#,
            Expect::errors(&["cannot find function `fn1` in this scope"]),
        ), @"
    Error: cannot find `fn1` in current scope
       ╭─[ main.rs:2:5 ]
       │
     2 │     fn1();
       │     ─┬─
       │      ╰─── not found
    ───╯
    "
    );
}

// =========================================================================
// `extern crate` at root: visible globally, accessible & importable by the
// declared name (or its rename) from every module without a leading `::`.
// =========================================================================

#[test]
fn extern_crate_rename_at_root_visible_in_all_modules() {
    expect_output_with_dependency(
        r#"
        pub fn fn1() {
            println!("{}", 42);
        }
        "#,
        r#"
        extern crate dep1 as renamed;

        mod a {
            pub fn invoke() {
                renamed::fn1();
            }
        }
        mod b {
            pub mod c {
                pub fn invoke() {
                    renamed::fn1();
                }
            }
        }

        fn main() {
            renamed::fn1();
            a::invoke();
            b::c::invoke();
        }
        "#,
        "
        42
        42
        42
        ",
    );
}

#[test]
fn extern_crate_rename_at_root_importable_via_use_from_another_module() {
    expect_output_with_dependency(
        r#"
        pub fn fn1() {
            println!("{}", 42);
        }
        "#,
        r#"
        extern crate dep1 as renamed;

        mod a {
            use renamed::fn1;
            pub fn invoke() {
                fn1();
            }
        }

        fn main() {
            a::invoke();
        }
        "#,
        "42",
    );
}

#[test]
fn extern_crate_at_root_visible_in_all_modules() {
    // Same shape as the renamed variant, but using the bare name `dep1`.
    // The name is also present in the extern prelude, so this test exercises
    // the redundant-but-accepted `extern crate dep1;` declaration.
    expect_output_with_dependency(
        r#"
        pub fn fn1() {
            println!("{}", 42);
        }
        "#,
        r#"
        extern crate dep1;

        mod a {
            pub fn invoke() {
                dep1::fn1();
            }
        }
        mod b {
            pub mod c {
                pub fn invoke() {
                    dep1::fn1();
                }
            }
        }

        fn main() {
            dep1::fn1();
            a::invoke();
            b::c::invoke();
        }
        "#,
        "
        42
        42
        42
        ",
    );
}

#[test]
fn extern_crate_at_root_importable_via_use_from_another_module() {
    expect_output_with_dependency(
        r#"
        pub fn fn1() {
            println!("{}", 42);
        }
        "#,
        r#"
        extern crate dep1;

        mod a {
            use dep1::fn1;
            pub fn invoke() {
                fn1();
            }
        }

        fn main() {
            a::invoke();
        }
        "#,
        "42",
    );
}

// =========================================================================
// `extern crate` in a non-root module: visible only inside that module.
// =========================================================================

#[test]
fn extern_crate_rename_in_module_visible_only_in_that_module() {
    expect_output_with_dependency(
        r#"
        pub fn fn1() {
            println!("{}", 42);
        }
        "#,
        r#"
        mod a {
            extern crate dep1 as r;
            pub fn invoke() {
                r::fn1();
            }
        }

        fn main() {
            a::invoke();
        }
        "#,
        "42",
    );
}

#[test]
fn extern_crate_rename_in_module_not_visible_outside() {
    assert_snapshot!(
        execute_with_dependency_expecting_error(
            r#"
            pub fn fn1() {
                println!("{}", 42);
            }
            "#,
            r#"
            mod a {
                extern crate dep1 as r;
            }

            fn main() {
                r::fn1();
            }
            "#,
            Expect::errors(&["cannot find module or crate `r` in this scope"]),
        ),
        @"
        Error: cannot find `r` in current scope
           ╭─[ main.rs:6:5 ]
           │
         6 │     r::fn1();
           │     ┬
           │     ╰── not found
        ───╯
        "
    );
}

#[test]
fn extern_crate_in_module_visible_only_in_that_module() {
    // Mirrors the renamed variant. Note: even without `extern crate dep1;`
    // the bare name `dep1` would be reachable inside `a` thanks to the
    // extern prelude — this test still exercises the in-module declaration
    // path for path resolution.
    expect_output_with_dependency(
        r#"
        pub fn fn1() {
            println!("{}", 42);
        }
        "#,
        r#"
        mod a {
            extern crate dep1;
            pub fn invoke() {
                dep1::fn1();
            }
        }

        fn main() {
            a::invoke();
        }
        "#,
        "42",
    );
}

#[test]
fn extern_crate_in_module_dep_still_visible_outside_via_extern_prelude() {
    // Without rename, `dep1` is *also* in the extern prelude, so even though
    // the in-module `extern crate` doesn't extend visibility outside `a`,
    // outer scopes can still reach the dep through the prelude. The renamed
    // counterpart `extern_crate_in_module_not_visible_outside` shows the
    // opposite: a rename `r` is only valid inside `a`.
    expect_output_with_dependency(
        r#"
        pub fn fn1() {
            println!("{}", 42);
        }
        "#,
        r#"
        mod a {
            extern crate dep1;
        }

        fn main() {
            dep1::fn1();
        }
        "#,
        "42",
    );
}

// =========================================================================
// `extern crate` not matching any dependency is rejected.
// =========================================================================

#[test]
fn extern_crate_unknown_dependency_rejected() {
    assert_snapshot!(
        execute_with_dependency_expecting_error(
            r#"
            pub fn fn1() {}
            "#,
            r#"
            extern crate nonexistent;

            fn main() {}
            "#,
            Expect::errors(&["can't find crate for `nonexistent`"]),
        ),
        @"
        Error: could not find `nonexistent` in the list of imported crates
           ╭─[ main.rs:1:14 ]
           │
         1 │ extern crate nonexistent;
           │              ─────┬─────
           │                   ╰─────── not found
        ───╯
        "
    );
}

// =========================================================================
// `extern crate` conflicts with another item in the same scope.
// Six cases: conflict with module / type / another extern crate, each with
// and without a rename.
// =========================================================================

#[test]
fn extern_crate_conflicts_with_module() {
    assert_snapshot!(
        execute_with_dependency_expecting_error(
            r#"
            pub fn fn1() {}
            "#,
            r#"
            mod dep1 {}
            extern crate dep1;

            fn main() {}
            "#,
            Expect::errors(&["the name `dep1` is defined multiple times"]),
        ),
        @"
    Error: the name `dep1` is defined multiple times
       ╭─[ main.rs:2:14 ]
       │
     1 │ mod dep1 {}
       │     ──┬─
       │       ╰─── previous definition of `dep1` here
     2 │ extern crate dep1;
       │              ──┬─
       │                ╰─── `dep1` redefined here
    ───╯
    "
    );
}

#[test]
fn extern_crate_with_rename_conflicts_with_module() {
    assert_snapshot!(
        execute_with_dependency_expecting_error(
            r#"
            pub fn fn1() {}
            "#,
            r#"
            mod x {}
            extern crate dep1 as x;

            fn main() {}
            "#,
            Expect::errors(&["the name `x` is defined multiple times"]),
        ),
        @"
    Error: the name `x` is defined multiple times
       ╭─[ main.rs:2:22 ]
       │
     1 │ mod x {}
       │     ┬
       │     ╰── previous definition of `x` here
     2 │ extern crate dep1 as x;
       │                      ┬
       │                      ╰── `x` redefined here
    ───╯
    "
    );
}

#[test]
fn extern_crate_conflicts_with_type() {
    assert_snapshot!(
        execute_with_dependency_expecting_error(
            r#"
            pub fn fn1() {}
            "#,
            r#"
            struct dep1 {}
            extern crate dep1;

            fn main() {}
            "#,
            Expect::errors(&["the name `dep1` is defined multiple times"]),
        ),
        @"
    Error: the name `dep1` is defined multiple times
       ╭─[ main.rs:2:14 ]
       │
     1 │ struct dep1 {}
       │        ──┬─
       │          ╰─── previous definition of `dep1` here
     2 │ extern crate dep1;
       │              ──┬─
       │                ╰─── `dep1` redefined here
    ───╯
    "
    );
}

#[test]
fn extern_crate_with_rename_conflicts_with_type() {
    assert_snapshot!(
        execute_with_dependency_expecting_error(
            r#"
            pub fn fn1() {}
            "#,
            r#"
            struct X {}
            extern crate dep1 as X;

            fn main() {}
            "#,
            Expect::errors(&["the name `X` is defined multiple times"]),
        ),
        @"
    Error: the name `X` is defined multiple times
       ╭─[ main.rs:2:22 ]
       │
     1 │ struct X {}
       │        ┬
       │        ╰── previous definition of `X` here
     2 │ extern crate dep1 as X;
       │                      ┬
       │                      ╰── `X` redefined here
    ───╯
    "
    );
}

#[test]
fn extern_crate_conflicts_with_another_extern_crate() {
    assert_snapshot!(
        execute_with_dependency_expecting_error(
            r#"
            pub fn fn1() {}
            "#,
            r#"
            extern crate dep1;
            extern crate dep1;

            fn main() {}
            "#,
            Expect::errors(&["the name `dep1` is defined multiple times"]),
        ),
        @"
        Error: the name `dep1` is defined multiple times
           ╭─[ main.rs:2:14 ]
           │
         1 │ extern crate dep1;
           │              ──┬─
           │                ╰─── previous definition of `dep1` here
         2 │ extern crate dep1;
           │              ──┬─
           │                ╰─── `dep1` redefined here
        ───╯
        "
    );
}

#[test]
fn extern_crate_with_rename_conflicts_with_another_extern_crate() {
    assert_snapshot!(
        execute_with_dependency_expecting_error(
            r#"
            pub fn fn1() {}
            "#,
            r#"
            extern crate dep1 as x;
            extern crate dep1 as x;

            fn main() {}
            "#,
            Expect::errors(&["the name `x` is defined multiple times"]),
        ),
        @"
        Error: the name `x` is defined multiple times
           ╭─[ main.rs:2:22 ]
           │
         1 │ extern crate dep1 as x;
           │                      ┬
           │                      ╰── previous definition of `x` here
         2 │ extern crate dep1 as x;
           │                      ┬
           │                      ╰── `x` redefined here
        ───╯
        "
    );
}

// =========================================================================
// `extern crate self`
// =========================================================================

#[test]
fn extern_crate_self_as_alias() {
    expect_output_with_dependency(
        r#"
        pub fn fn1() {}
        "#,
        r#"
        extern crate self as me;

        fn helper() {
            println!("{}", 7);
        }

        fn main() {
            me::helper();
        }
        "#,
        "7",
    );
}

#[test]
fn extern_crate_self_without_rename_rejected() {
    assert_snapshot!(
        execute_with_dependency_expecting_error(
            r#"
            pub fn fn1() {}
            "#,
            r#"
            extern crate self;

            fn main() {}
            "#,
            Expect::errors(&["`extern crate self;` requires renaming"]),
        ),
        @"
        Error: `extern crate self;` requires renaming
           ╭─[ main.rs:1:1 ]
           │
         1 │ extern crate self;
           │ ─────────┬────────
           │          ╰────────── missing `as name`
        ───╯
        "
    );
}

#[test]
fn extern_crate_self_as_self_rejected() {
    assert_snapshot!(
        execute_with_dependency_expecting_error(
            r#"
            pub fn fn1() {}
            "#,
            r#"
            extern crate self as self;

            fn main() {}
            "#,
            Expect::errors(&["expected identifier, found keyword `self`"]),
        ),
        @"
        Error: expected identifier, found keyword `self`
           ╭─[ main.rs:1:22 ]
           │
         1 │ extern crate self as self;
           │                      ──┬─
           │                        ╰─── invalid syntax
        ───╯
        "
    );
}

#[test]
fn extern_crate_self_as_crate_rejected() {
    assert_snapshot!(
        execute_with_dependency_expecting_error(
            r#"
            pub fn fn1() {}
            "#,
            r#"
            extern crate self as crate;

            fn main() {}
            "#,
            Expect::errors(&["expected identifier, found keyword `crate`"]),
        ),
        @"
        Error: expected identifier, found keyword `crate`
           ╭─[ main.rs:1:22 ]
           │
         1 │ extern crate self as crate;
           │                      ──┬──
           │                        ╰──── invalid syntax
        ───╯
        "
    );
}

#[test]
fn dependency_cannot_access_main_crate() {
    assert_snapshot!(
        execute_with_dependency_expecting_error(
            r#"
            pub fn fn1() {
                fn2();
            }
            "#,
            r#"
            fn fn2() {}
            fn main() {
                dep1::fn1();
            }
            "#,
            Expect::errors(&["cannot find function `fn2` in this scope"]),
        ), @"
    Error: cannot find `fn2` in current scope
       ╭─[ dep1/src/lib.rs:2:5 ]
       │
     2 │     fn2();
       │     ─┬─
       │      ╰─── not found
    ───╯
    "
    );
}

#[test]
fn crate_path_in_dependency_fn() {
    expect_output_with_dependency(
        r#"
        pub fn fn1() -> u32 {
            crate::m::fn2()
        }
        mod m {
            pub fn fn2() -> u32 {
                1
            }
        }
        "#,
        r#"
        fn main() {
            println!("{}", dep1::fn1());
        }
        "#,
        "1",
    );
}

#[test]
fn crate_path_in_dependency_method() {
    expect_output_with_dependency(
        r#"
        pub struct S;
        impl S {
            pub fn fn1(&self) -> u32 {
                crate::m::fn2()
            }
        }
        mod m {
            pub fn fn2() -> u32 {
                1
            }
        }
        "#,
        r#"
        fn main() {
            println!("{}", dep1::S.fn1());
        }
        "#,
        "1",
    );
}
