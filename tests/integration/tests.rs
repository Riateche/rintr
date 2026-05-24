use crate::runner::execute_tests_from_file;

#[test]
fn basic_test_success() -> anyhow::Result<()> {
    execute_tests_from_file("../inputs/test_success.rs")
}

#[test]
fn basic_test_failure() {
    execute_tests_from_file("../inputs/test_failure.rs")
        .expect_err("test_failure should fail when run as a test suite");
}

#[test]
fn basic_test_multi() -> anyhow::Result<()> {
    execute_tests_from_file("../inputs/test_multi.rs")
}
