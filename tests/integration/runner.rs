use {
    crate::error::with_thread_local_config_for_test,
    itertools::Itertools,
    panic_message::get_panic_message,
    proc_macro2::Span,
    regex::Regex,
    rintr::{
        ALLOC_PACKAGE_ID, CORE_PACKAGE_ID, DEFAULT_PACKAGE_ID, Error, ErrorId, ErrorLevel,
        ExecutionOptions, Interpreter, PackageConfig, PackageId, Result,
    },
    std::{
        panic::catch_unwind,
        path::Path,
        sync::{
            Once, OnceLock,
            atomic::{AtomicU64, Ordering},
            mpsc,
        },
        thread,
    },
    syn::Ident,
};

/// One interpreter per configuration, indexed by `overflow_checks`.
///
/// Kept for the whole run and shared by every test, which run concurrently: each test loads
/// a package of its own and nothing is ever removed, so what one test memoizes about `core`
/// and `alloc` is reused by all the others.
static INTERPRETERS: [OnceLock<Result<Interpreter>>; 2] = [OnceLock::new(), OnceLock::new()];

/// The shared interpreter for `overflow_checks`, built on first use.
pub fn init(overflow_checks: bool) -> Interpreter {
    rintr::tracing::init_for_test();
    // Building one takes seconds and runs on a single thread. Build the other configuration
    // meanwhile, rather than when its first test asks for it.
    static PREBUILD_OTHER: Once = Once::new();
    PREBUILD_OTHER.call_once(|| {
        thread::Builder::new()
            .stack_size(HOST_STACK_SIZE)
            .spawn(move || interpreter(!overflow_checks))
            .expect("failed to spawn interpreter thread");
    });
    interpreter(overflow_checks)
}

fn interpreter(overflow_checks: bool) -> Interpreter {
    INTERPRETERS[usize::from(overflow_checks)]
        .get_or_init(|| {
            catch_unwind(|| {
                Interpreter::builder()
                    .overflow_checks(overflow_checks)
                    .set_cache_enabled(false)
                    .build()
            })
            .map_err(|panic| {
                Error::new_spanless(
                    ErrorId::Internal,
                    get_panic_message(&panic).unwrap_or("panic"),
                    ErrorLevel::Detailed,
                )
            })
            .flatten()
        })
        .as_ref()
        .expect("initialization failed")
        .clone()
}

/// A package id that no other test uses, for a crate named `crate_name`.
pub fn unique_package_id(crate_name: &str) -> PackageId {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    PackageId::new(format!("rintr://test/{n}/{crate_name}"), crate_name.into())
}

/// A unique id for a test's main crate. Displayed as `crate`, like [`DEFAULT_PACKAGE_ID`].
pub fn unique_main_package_id() -> PackageId {
    unique_package_id(DEFAULT_PACKAGE_ID.display())
}

/// Execute the code and return stdout.
#[track_caller]
pub fn execute(code: &str) -> String {
    try_execute(code).expect("execution failed")
}

#[track_caller]
pub fn assert_output_with(f: impl FnOnce(&str) -> String, code: &str, stdout: &str) {
    let code = strip_code_block(code);
    let actual = f(&code);
    let expected = strip_code_block(stdout);
    if actual != expected {
        panic!(
            "output mismatch!\n\
            ---[ Code ]---\n\
            {code}\n\
            ---[ Expected ]---\n\
            {expected}\n\
            ---[ Actual ]---\n\
            {actual}\n\
            ----------"
        );
    }
}

#[track_caller]
pub fn assert_output(code: &str, stdout: &str) {
    assert_output_with(execute, code, stdout)
}

#[track_caller]
pub fn assert_output_with_limits(code: &str, stdout: &str, limits: ExecutionLimits) {
    assert_output_with(
        |code| {
            try_execute_common_with("main.rs", code, false, false, true, limits)
                .expect("execution failed")
        },
        code,
        stdout,
    )
}

/// Remove empty line from start/end (if any) and remove indentation
/// (based on indentation of the first line).
pub fn strip_code_block(code: &str) -> String {
    let mut lines = code.split("\n").map(|s| s.to_owned()).collect_vec();
    // Remove first and last line, if empty.
    if lines.first().is_some_and(|line| line.is_empty()) {
        lines.remove(0);
    }
    if lines.last().is_some_and(|line| line.is_empty()) {
        lines.pop();
    }
    let indent = lines
        .first()
        .map_or(0, |line| line.chars().take_while(|c| *c == ' ').count());
    for line in &mut lines {
        if line.is_empty() {
            continue;
        }
        assert!(line[..indent].chars().all(|c| c == ' '));
        *line = line[indent..].to_owned();
    }

    // Try to remove empty last line again after removing indent.
    if lines.last().is_some_and(|line| line.is_empty()) {
        lines.pop();
    }

    let mut output = lines.join("\n");
    // Ensure "\n" after last line as well.
    output.push('\n');
    output
}

#[track_caller]
pub fn try_execute(code: &str) -> anyhow::Result<String> {
    try_execute_common("main.rs", code, false, false, true)
}

/// Interpreter limits a test wants to run under. They apply to that one execution only.
#[derive(Debug, Clone, Copy)]
pub struct ExecutionLimits {
    pub stack_size: usize,
    pub max_call_depth: usize,
}

impl Default for ExecutionLimits {
    fn default() -> Self {
        Self {
            stack_size: rintr::DEFAULT_STACK_SIZE,
            max_call_depth: rintr::DEFAULT_MAX_CALL_DEPTH,
        }
    }
}

#[track_caller]
pub fn execute_expecting_error(code: &str) -> String {
    execute_expecting_error_with(code, ExecutionLimits::default())
}

#[track_caller]
pub fn execute_expecting_error_with(code: &str, limits: ExecutionLimits) -> String {
    match try_execute_common_with("main.rs", code, false, false, true, limits) {
        Ok(stdout) => panic!(
            "expected failure, but execute was successful\n\
            ----------\n\
            code:\n{code}\n\n\
            ----------\n\
            stdout:\n{stdout}"
        ),
        Err(err) => {
            println!("err: {err:?}");
            hide_core_line_numbers(&with_thread_local_config_for_test(|| err.to_string()))
        }
    }
}

/// Replace every line number that points into `core` with a fixed one.
///
/// They move whenever the toolchain's standard library does, and they can also depend on
/// current system.
/// Both the header of a `core.rs` group and every source line quoted inside it are blanked;
/// `main.rs` groups keep their numbers, since those are the ones a test is actually about.
fn hide_core_line_numbers(text: &str) -> String {
    let header = Regex::new(r"^(\s*[╭├]─\[ )([^:\]]+)(:)\d+:\d+( \])").unwrap();
    let quoted_line = Regex::new(r"^(\s*)(\d+)( *│)").unwrap();
    let mut in_core = false;
    let mut output = String::with_capacity(text.len());
    for line in text.split_inclusive('\n') {
        if let Some(captures) = header.captures(line) {
            in_core = &captures[2] == "core.rs";
            if in_core {
                output.push_str(&header.replace(line, "${1}${2}${3}999:9${4}"));
                continue;
            }
        } else if in_core && let Some(captures) = quoted_line.captures(line) {
            // Blanked rather than dropped, so the `│` column stays where it was and the
            // annotations underneath still line up with the code they point at.
            let blanked = format!(
                "{}{}{}",
                &captures[1],
                " ".repeat(captures[2].len()),
                &captures[3]
            );
            output.push_str(&quoted_line.replace(line, blanked.as_str()));
            continue;
        }
        output.push_str(line);
    }
    output
}

/// Load `code` and render the lowered body of `fn_name` as Rust-like source.
#[track_caller]
pub fn lowered_body(code: &str, fn_name: &str) -> String {
    with_large_stack(|| lowered_body_inner(code, fn_name))
}

fn lowered_body_inner(code: &str, fn_name: &str) -> String {
    let code = strip_code_block(code);
    let interpreter = init(false);
    let package_id = unique_main_package_id();
    let core = interpreter
        .package_as_dependency_config(&CORE_PACKAGE_ID)
        .expect("missing core");
    let alloc = interpreter
        .package_as_dependency_config(&ALLOC_PACKAGE_ID)
        .expect("missing alloc");
    interpreter
        .load_package(
            PackageConfig {
                package_id: package_id.clone(),
                crate_name: Ident::new(package_id.display(), Span::call_site()),
                overflow_checks: false,
                test: false,
                dependencies: [("core".to_owned(), core), ("alloc".to_owned(), alloc)]
                    .into_iter()
                    .collect(),
            },
            "main.rs",
            &code,
            false,
        )
        .expect("failed to load code");
    match interpreter.lowered_body(&package_id, fn_name) {
        Ok(body) => body,
        Err(error) => with_thread_local_config_for_test(|| error.to_string()),
    }
}

/// Assert on the lowered body of a function, as Rust-like source.
#[macro_export]
macro_rules! assert_body {
    ($code:literal, $fn_name:literal, @$snapshot:literal) => {
        $crate::assert_snapshot!($crate::runner::lowered_body($code, $fn_name), @$snapshot);
    };
}

#[macro_export]
macro_rules! assert_error {
    ($code:literal, @$snapshot:literal) => {
        $crate::assert_snapshot!($crate::runner::execute_expecting_error($code), @$snapshot);
    };
    ($code:literal, $limits:expr, @$snapshot:literal) => {
        $crate::assert_snapshot!(
            $crate::runner::execute_expecting_error_with($code, $limits),
            @$snapshot
        );
    };
}

pub fn execute_file(path: impl AsRef<Path>) -> anyhow::Result<String> {
    let content = fs_err::read_to_string(path.as_ref())?;
    try_execute_common(
        &path.as_ref().display().to_string(),
        &content,
        false,
        false,
        true,
    )
}

#[track_caller]
pub fn try_execute_common(
    file_name: &str,
    code: &str,
    overflow_checks: bool,
    test: bool,
    capture_stdout: bool,
) -> anyhow::Result<String> {
    try_execute_common_with(
        file_name,
        code,
        overflow_checks,
        test,
        capture_stdout,
        ExecutionLimits::default(),
    )
}

/// Host stack for the thread an interpreter runs on.
const HOST_STACK_SIZE: usize = 64 * 1024 * 1024;

#[track_caller]
pub fn try_execute_common_with(
    file_name: &str,
    code: &str,
    overflow_checks: bool,
    test: bool,
    capture_stdout: bool,
    limits: ExecutionLimits,
) -> anyhow::Result<String> {
    with_large_stack(|| {
        try_execute_common_with_inner(
            file_name,
            code,
            overflow_checks,
            test,
            capture_stdout,
            limits,
        )
    })
}

/// Run `f` on a thread with [`HOST_STACK_SIZE`] of stack.
///
/// Every use of the interpreter goes through this: whichever test touches it first loads
/// `core` and `alloc`, and loading code does not fit in the default test thread stack.
pub fn with_large_stack<T: Send>(f: impl FnOnce() -> T + Send) -> T {
    thread::scope(|scope| {
        thread::Builder::new()
            .stack_size(HOST_STACK_SIZE)
            .spawn_scoped(scope, f)
            .expect("failed to spawn interpreter thread")
            .join()
            .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
    })
}

fn try_execute_common_with_inner(
    file_name: &str,
    code: &str,
    overflow_checks: bool,
    test: bool,
    capture_stdout: bool,
    limits: ExecutionLimits,
) -> anyhow::Result<String> {
    let code = strip_code_block(code);
    let interpreter = init(overflow_checks);
    let package_id = unique_main_package_id();

    let mut options = ExecutionOptions {
        stack_size: limits.stack_size,
        max_call_depth: limits.max_call_depth,
        ..ExecutionOptions::default()
    };
    let mut stdout_receiver = None;
    if capture_stdout {
        let (sender, receiver) = mpsc::sync_channel(1000);
        options.stdout_sender = Some(sender);
        stdout_receiver = Some(receiver);
    }

    let core_dependency_config = interpreter.package_as_dependency_config(&CORE_PACKAGE_ID)?;
    let alloc_dependency_config = interpreter.package_as_dependency_config(&ALLOC_PACKAGE_ID)?;
    interpreter.load_package(
        PackageConfig {
            package_id: package_id.clone(),
            crate_name: Ident::new(package_id.display(), Span::call_site()),
            overflow_checks,
            test,
            dependencies: [
                ("core".to_owned(), core_dependency_config),
                ("alloc".to_owned(), alloc_dependency_config),
            ]
            .into_iter()
            .collect(),
        },
        file_name,
        &code,
        false,
    )?;
    interpreter.execute_entry_point(&package_id, &options)?;
    if let Some(stdout_receiver) = stdout_receiver {
        Ok(stdout(stdout_receiver))
    } else {
        Ok(String::new())
    }
}

pub fn stdout(receiver: mpsc::Receiver<Vec<u8>>) -> String {
    let mut buf = Vec::new();
    while let Ok(chunk) = receiver.try_recv() {
        buf.extend(chunk);
    }
    String::from_utf8(buf).expect("non-utf8 stdout")
}

#[track_caller]
pub fn execute_tests_expecting_error(code: &str) -> String {
    match try_execute_common("main.rs", code, false, true, true) {
        Ok(stdout) => panic!(
            "expected failure, but execute was successful\n\
            ----------\n\
            code:\n{code}\n\n\
            ----------\n\
            stdout:\n{stdout}"
        ),
        Err(err) => {
            println!("err: {err:?}");
            with_thread_local_config_for_test(|| err.to_string())
        }
    }
}

pub fn execute_tests_from_file(path: &str, capture_stdout: bool) -> anyhow::Result<String> {
    let absolute_path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/integration")
        .join(path);
    let content = fs_err::read_to_string(absolute_path)?;
    try_execute_common(path, &content, false, true, capture_stdout)
}
