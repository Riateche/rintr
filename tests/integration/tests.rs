use {
    crate::{
        error::with_thread_local_config_for_test,
        runner::{execute_tests_expecting_error, execute_tests_from_file},
        rustc::Expect,
    },
    insta::assert_snapshot,
};

#[test]
fn basic_test_success() {
    let stdout = execute_tests_from_file("../inputs/test_success.rs", true).unwrap();
    assert_snapshot!(stdout, @"
    running 1 test
    test test_success ... ok

    test result: ok. 1 passed; 0 failed;
    ");
}

#[test]
fn basic_test_failure() {
    let error = execute_tests_from_file("../inputs/test_failure.rs", true).unwrap_err();
    let error = with_thread_local_config_for_test(|| error.to_string());
    assert_snapshot!(error, @"Error: 1 test(s) failed");
}

#[test]
fn basic_test_multi() {
    let stdout = execute_tests_from_file("../inputs/test_multi.rs", true).unwrap();
    assert_snapshot!(stdout, @"
    running 3 tests
    test test_1 ... ok
    test test_2 ... ok
    test test_3 ... ok

    test result: ok. 3 passed; 0 failed;
    ");
}

#[test]
fn skips_not_test_fn() {
    let stdout = execute_tests_from_file("../inputs/test_with_not_test_fn.rs", true).unwrap();
    assert_snapshot!(stdout, @"
    running 2 tests
    test test_1 ... ok
    test test_2 ... ok

    test result: ok. 2 passed; 0 failed;
    ");
}

#[test]
fn test_with_argument() {
    assert_snapshot!(execute_tests_expecting_error(
        r#"
        #[test]
        fn test_with_arg(x: u32) {}
        "#,
        Expect::compile_error(&["functions used as tests can not have any arguments"])),

        @"
    Error: test function cannot have arguments
       ╭─[ main.rs:2:18 ]
       │
     2 │ fn test_with_arg(x: u32) {}
       │                  ───┬──
       │                     ╰──── not allowed
    ───╯
    "
    );
}
