use {
    crate::runner::{init, strip_code_block},
    insta::assert_snapshot,
    rintr::{DEFAULT_PACKAGE_ID, PackageId, ScopePath, suppress_color},
};

#[track_caller]
fn execute_with_dependency(dep_source: &str, main_source: &str) -> anyhow::Result<String> {
    let mut interpreter = init().build();

    let dep1 = PackageId::new_ephemeral("dep1");
    interpreter.add_crate(dep1.clone())?;

    interpreter.load_source(
        &ScopePath::new_package_root(dep1.clone()),
        Some("dep1/src/lib.rs".into()),
        &strip_code_block(dep_source),
    )?;

    interpreter.add_dependency(&DEFAULT_PACKAGE_ID, &dep1, "dep1")?;

    let default_scope = interpreter.default_scope_path().clone();
    interpreter.load_source(
        &default_scope,
        Some("main.rs".into()),
        &strip_code_block(main_source),
    )?;
    interpreter.execute_entry_point()?;
    Ok(str::from_utf8(interpreter.stdout())?.to_owned())
}

#[track_caller]
fn expect_output(dep_source: &str, main_source: &str, expected: &str) {
    let output = execute_with_dependency(dep_source, main_source).expect("execution failed");
    assert_eq!(output, expected, "output mismatch");
}

#[track_caller]
pub fn execute_with_dependency_expecting_error(dep_source: &str, main_source: &str) -> String {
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
            suppress_color(|| err.to_string())
        }
    }
}

#[test]
fn dependency_by_path() {
    expect_output(
        r#"
        pub fn fn1() {
            println!("{}", 42_u32);
        }
        "#,
        r#"
        fn main() {
            dep1::fn1();
        }
        "#,
        "42\n",
    );
}

#[test]
fn dependency_by_path_with_leading_colon() {
    expect_output(
        r#"
        pub fn fn1() {
            println!("{}", 42_u32);
        }
        "#,
        r#"
        fn main() {
            ::dep1::fn1();
        }
        "#,
        "42\n",
    );
}

#[test]
fn use_dependency() {
    expect_output(
        r#"
        pub fn fn1() {
            println!("{}", 42_u32);
        }
        "#,
        r#"
        use dep1::fn1;

        fn main() {
            fn1();
        }
        "#,
        "42\n",
    );
}

#[test]
fn leading_colon_unknown_crate() {
    assert_snapshot!(
        execute_with_dependency_expecting_error(
            r#"
            pub fn fn1() {
                println!("{}", 42_u32);
            }
            "#,
            r#"
            fn main() {
                ::dep2::fn1();
            }
            "#,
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
                println!("{}", 42_u32);
            }
            "#,
            r#"
            fn main() {
                fn1();
            }
            "#,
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
