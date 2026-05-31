use crate::runner::init;

#[test]
#[ignore]
fn core_tests() -> anyhow::Result<()> {
    let mut interpreter = init().run_tests(true).build();
    interpreter.execute_file("./tests/rust_repo/library/coretests/tests/bool.rs")
}
