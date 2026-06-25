use {
    crate::runner::{execute_file, init, strip_code_block},
    anyhow::{Context, anyhow},
    panic_message::panic_message,
    regex::Regex,
    std::{
        panic::catch_unwind,
        path::{Path, PathBuf},
    },
};

#[test]
fn load_core() -> anyhow::Result<()> {
    let mut interpreter = init().load_core(true).build();
    let scope = interpreter.default_scope_path().clone();
    interpreter.load_source(
        &scope,
        Some("main.rs".into()),
        &strip_code_block(
            r#"
            use core::num::FpCategory;

            fn main() {
                let a = FpCategory::Zero;
                println!("{}", a);
            }
            "#,
        ),
    )?;
    interpreter.execute_entry_point()?;
    let stdout = str::from_utf8(interpreter.stdout())?;
    assert_eq!(stdout, "Zero\n");
    Ok(())
}

#[test]
#[ignore]
fn core_tests() -> anyhow::Result<()> {
    let mut interpreter = init().run_tests(true).capture_stdout(false).build();
    let scope = interpreter.default_scope_path().clone();
    interpreter.load_source_file(&scope, "./tests/rust_repo/library/coretests/tests/bool.rs")?;
    interpreter.execute_entry_point()
}

struct Test {
    rs_path: PathBuf,
    #[expect(dead_code)]
    stderr_path: Option<PathBuf>,
    kind: TestKind,
}

enum TestKind {
    CheckFail,
    CheckPass,
    RunPass,
    RunFail,
}

#[test]
#[ignore]
fn ui_tests() -> anyhow::Result<()> {
    let ui_tests_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/rust_repo/tests/ui");
    let mut categories = Vec::new();
    for item in fs_err::read_dir(&ui_tests_dir)? {
        let path = item?.path();
        if path.is_dir() {
            categories.push(
                path.file_name()
                    .context("invalid path")?
                    .to_str()
                    .context("invalid dir name")?
                    .to_owned(),
            );
        }
    }

    let mut stats = Vec::new();

    // let directive_regex = Regex::new(r"(?m)^//@")?;
    let directive_regex = Regex::new(r"(?m)^//@\s*(\[[\w-]+\]){0,1}\s*([\w-]+)")?;
    let error_regex = Regex::new(r"(?i)[?^~|]\s{0,1}(error|raw)")?;

    for category in &categories {
        println!("running UI tests category: {category}");
        let dir = ui_tests_dir.join(category);
        let mut tests = Vec::new();
        let mut num_check_pass_tests = 0;
        let mut num_run_pass_tests = 0;
        let mut num_run_fail_tests = 0;
        let mut num_check_fail_tests = 0;
        'files: for item in fs_err::read_dir(dir)? {
            let path = item?.path();
            if path.extension().is_some_and(|ext| ext == "rs") {
                let content = fs_err::read_to_string(&path)?;
                let mut kind = None;
                for directive in directive_regex.captures_iter(&content) {
                    let directive_name = directive.get(2).context("missing capture")?;
                    match directive_name.as_str() {
                        "ignore-auxiliary" | "ignore-test" => continue 'files,
                        "known-bug" | "failure-status" | "check-fail" | "build-fail"
                        | "should-ice" | "should-fail" => kind = Some(TestKind::CheckFail),
                        "check-pass" | "build-pass" => kind = Some(TestKind::CheckPass),
                        "run-pass" => kind = Some(TestKind::RunPass),
                        "run-fail" | "run-crash" | "run-fail-or-crash" => {
                            kind = Some(TestKind::RunFail)
                        }
                        _ => {}
                    }
                }

                let stderr_path = path.with_extension("stderr");
                let stderr_path = if stderr_path.try_exists()? {
                    Some(stderr_path)
                } else {
                    None
                };

                if error_regex.is_match(&content)
                    || path.with_extension("svg").try_exists()?
                    || path.with_extension("unicode.svg").try_exists()?
                    || stderr_path.is_some()
                {
                    kind = Some(TestKind::CheckFail);
                }

                if content.contains("//@ ignore-auxiliary") {
                    continue;
                }

                let test = Test {
                    kind: kind
                        .with_context(|| format!("can't determine test type for {:?}", path))?,
                    rs_path: path,
                    stderr_path,
                };
                match test.kind {
                    TestKind::CheckFail => num_check_fail_tests += 1,
                    TestKind::CheckPass => num_check_pass_tests += 1,
                    TestKind::RunPass => num_run_pass_tests += 1,
                    TestKind::RunFail => num_run_fail_tests += 1,
                }
                tests.push(test);
            }
        }
        println!(
            "found {num_check_pass_tests} check-pass tests, \
            {num_run_pass_tests} run-pass tests, \
            {num_run_fail_tests} run-fail tests, \
            {num_check_fail_tests} check-fail tests"
        );
        // We ignore expected failure tests for now.
        tests.retain(|test| matches!(test.kind, TestKind::CheckPass | TestKind::RunPass));
        let mut num_passed = 0;
        for (i, test) in tests.iter().enumerate() {
            println!(
                "[{}/{}] {}: ",
                i + 1,
                tests.len(),
                test.rs_path
                    .file_stem()
                    .context("missing file name")?
                    .display(),
            );
            let result = if [
                "parser/survive-peano-lesson-queue.rs",
                "parser/super-fast-paren-parsing.rs",
                "associated-consts/issue-93775.rs",
            ]
            .iter()
            .any(|ignored| test.rs_path.ends_with(ignored))
            {
                Err(anyhow!("ignored (stack overflow"))
            } else {
                catch_unwind(|| execute_file(&test.rs_path))
                    .map_err(|panic| anyhow!(panic_message(&panic).to_owned()))
                    .and_then(|x| x)
            };
            let ok = match test.kind {
                TestKind::CheckFail | TestKind::RunFail => result.is_err(),
                TestKind::CheckPass | TestKind::RunPass => result.is_ok(),
            };

            println!("{}", if ok { "passed" } else { "FAILED" });
            if ok {
                num_passed += 1;
            } else {
                println!("------------------");
                match result {
                    Ok(stdout) => {
                        println!("expected error, got ok; stdout:\n{stdout}");
                    }
                    Err(err) => {
                        println!("execution failed: {err:?}");
                    }
                }
                println!("------------------");
            }
        }
        stats.push(format!(
            "{}: {} out of {} passed",
            category,
            num_passed,
            tests.len()
        ));
    }
    for stat in stats {
        println!("{stat}");
    }
    Ok(())
}
