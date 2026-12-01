//! Validation of test programs against the real compiler.
//!
//! Every program a test runs through rintr is also built and run with cargo, so that a test
//! cannot encode behaviour real Rust does not have: a program expected to succeed has to
//! print the same output there, and one expected to fail has to fail there too, for the
//! reason the test names.
//!
//! cargo runs on a thread of its own while rintr executes the program, and what it produced is
//! cached by the content of the project, so an unchanged test costs nothing the next time.
//! Everything is kept in `target/tmp/rustc_check`: the cache, the projects while they are
//! being built, and `stats.txt`, which counts the cargo runs of the last test run and the
//! results it took from the cache instead.
//!
//! Set `RINTR_TEST_RUSTC=0` to turn this off.

use {
    serde::{Deserialize, Serialize},
    std::{
        collections::BTreeMap,
        fmt::Write as _,
        hash::{DefaultHasher, Hash, Hasher},
        path::{Path, PathBuf},
        process::{Command, Stdio},
        sync::{
            Mutex, Once, OnceLock,
            atomic::{AtomicU64, Ordering},
        },
        thread::{self, JoinHandle},
    },
};

/// The toolchain for programs that declare `#![feature(..)]`. Everything else is built with
/// the stable toolchain the repository pins.
///
/// CI installs the same one: keep `.github/workflows/ci.yml` in sync.
pub const NIGHTLY_TOOLCHAIN: &str = "nightly-2026-06-06";

/// Bumped whenever a change to this module makes cached results stale.
const CACHE_VERSION: u32 = 2;

/// Name of the binary of a single-program project. Its source is `main.rs` at the project
/// root, so the paths `rustc` reports are the ones rintr does.
const MAIN_BIN: &str = "main";

/// Whether programs are validated against `rustc` in this run.
pub fn enabled() -> bool {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| !std::env::var("RINTR_TEST_RUSTC").is_ok_and(|value| value == "0"))
}

/// What `rustc` is expected to make of a program rintr rejects.
#[derive(Debug, Clone)]
pub enum Expect {
    /// It fails as well, at compile time or when run. Each of these texts is contained in a
    /// message or a label of the compiler's errors, or in the stderr of the failed run.
    Errors(Vec<String>),
    /// It builds and runs successfully: the error is a limitation of rintr.
    Accepts,
    /// It only has to compile the program, which is not run, for the given reason: the
    /// program has undefined behaviour, or fails on a limit only the interpreter has.
    Skip(#[allow(dead_code, reason = "explains the test to its reader")] &'static str),
}

impl Expect {
    pub fn errors(texts: &[&str]) -> Self {
        Self::Errors(texts.iter().map(|text| (*text).to_owned()).collect())
    }
}

/// The `rustc: ..` argument of `assert_error!`, as an [`Expect`].
#[macro_export]
macro_rules! rustc_expect {
    (accepts) => {
        $crate::rustc::Expect::Accepts
    };
    (skip($reason:literal)) => {
        $crate::rustc::Expect::Skip($reason)
    };
    ([$($text:literal),+ $(,)?]) => {
        $crate::rustc::Expect::errors(&[$($text),+])
    };
    ($text:literal) => {
        $crate::rustc::Expect::errors(&[$text])
    };
}

/// A cargo project to build: one or more programs, sharing their settings.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Project {
    /// Source of each binary.
    pub bins: Vec<String>,
    /// Source of the library the binaries depend on as `dep1`.
    pub dep1: Option<String>,
    pub overflow_checks: bool,
    /// Build and run the `#[test]` functions rather than `main`.
    pub test: bool,
    /// Run what was built. Otherwise the programs only have to compile.
    pub run: bool,
}

impl Project {
    pub fn new(code: &str) -> Self {
        Self {
            bins: vec![code.to_owned()],
            dep1: None,
            overflow_checks: false,
            test: false,
            run: true,
        }
    }

    fn toolchain(&self) -> Option<&'static str> {
        let uses_features = self
            .bins
            .iter()
            .chain(&self.dep1)
            .any(|code| code.contains("#![feature("));
        uses_features.then_some(NIGHTLY_TOOLCHAIN)
    }
}

/// What became of one binary of a [`Project`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BinResult {
    /// Messages and labels of the compiler's errors, notes and suggestions included.
    pub errors: Vec<String>,
    /// The errors as the compiler prints them.
    pub rendered: String,
    pub built: bool,
    /// The run of the binary, if it was built and the project asked for it to be run.
    pub run: Option<Run>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Run {
    pub success: bool,
    pub stdout: String,
    pub stderr: String,
}

impl BinResult {
    fn succeeded(&self) -> bool {
        self.run.as_ref().is_some_and(|run| run.success)
    }

    /// Everything `rustc` and the program reported, for a failure message.
    fn describe(&self) -> String {
        let mut text = String::new();
        if let Some(run) = &self.run {
            let outcome = if run.success { "succeeded" } else { "failed" };
            write!(
                text,
                "build succeeded, run {outcome}\n\
                ---[ rustc: stdout ]---\n\
                {}\n\
                ---[ rustc: stderr ]---\n\
                {}",
                run.stdout, run.stderr
            )
            .unwrap();
        } else if self.built {
            text.push_str("build succeeded");
        } else {
            write!(
                text,
                "build failed\n---[ rustc: errors ]---\n{}",
                self.rendered
            )
            .unwrap();
        }
        text
    }

    /// The program has to build, run successfully and print `expected_stdout`.
    #[track_caller]
    pub fn check_output(&self, code: &str, expected_stdout: &str) {
        let matches = self
            .run
            .as_ref()
            .is_some_and(|run| run.success && run.stdout == expected_stdout);
        if !matches {
            panic!(
                "rustc disagrees: expected a successful run with the same output\n\
                ---[ Code ]---\n\
                {code}\n\
                ---[ Expected ]---\n\
                {expected_stdout}\n\
                ---[ rustc ]---\n\
                {}\n\
                ----------",
                self.describe()
            );
        }
    }

    /// The program has to pass or fail, without regard to what it prints.
    #[track_caller]
    pub fn check_success(&self, code: &str, expected: bool) {
        if self.succeeded() != expected {
            panic!(
                "rustc disagrees: expected success = {expected}\n\
                ---[ Code ]---\n\
                {code}\n\
                ---[ rustc ]---\n\
                {}\n\
                ----------",
                self.describe()
            );
        }
    }

    /// The program is one rintr rejects with `rintr_error`; `rustc` has to treat it as
    /// `expect` says.
    #[track_caller]
    pub fn check_expect(&self, code: &str, expect: &Expect, rintr_error: &str) {
        let problem = match expect {
            Expect::Skip(_) => {
                if self.built {
                    return;
                }
                "expected rustc to compile the program".to_owned()
            }
            Expect::Accepts => {
                if self.succeeded() {
                    return;
                }
                "expected rustc to accept the program".to_owned()
            }
            Expect::Errors(texts) => {
                if self.succeeded() {
                    "expected rustc to reject the program, or the program to fail".to_owned()
                } else {
                    let stderr;
                    let haystacks = if let Some(run) = &self.run {
                        stderr = [run.stderr.clone()];
                        &stderr[..]
                    } else {
                        &self.errors[..]
                    };
                    let missing = texts
                        .iter()
                        .filter(|text| !haystacks.iter().any(|haystack| haystack.contains(*text)))
                        .collect::<Vec<_>>();
                    if missing.is_empty() {
                        return;
                    }
                    format!("rustc failed, but its errors do not contain {missing:?}")
                }
            }
        };
        panic!(
            "rustc disagrees: {problem}\n\
            ---[ Code ]---\n\
            {code}\n\
            ---[ rintr ]---\n\
            {rintr_error}\n\
            ---[ rustc ]---\n\
            {}\n\
            ----------",
            self.describe()
        );
    }
}

/// A [`Project`] being built and run in the background.
pub struct Pending(Option<JoinHandle<Vec<BinResult>>>);

impl Pending {
    /// A check that is not going to happen.
    pub fn none() -> Self {
        Self(None)
    }

    /// The result for each binary, in order. `None` if validation is off.
    pub fn wait(self) -> Option<Vec<BinResult>> {
        let handle = self.0?;
        Some(
            handle
                .join()
                .unwrap_or_else(|panic| std::panic::resume_unwind(panic)),
        )
    }

    /// The result of the only binary. `None` if validation is off.
    pub fn wait_single(self) -> Option<BinResult> {
        let mut results = self.wait()?;
        assert_eq!(results.len(), 1, "expected a single binary");
        results.pop()
    }
}

/// Start building and running `project`, unless validation is off.
pub fn spawn(project: Project) -> Pending {
    if !enabled() || project.bins.is_empty() {
        return Pending::none();
    }
    let handle = thread::Builder::new()
        .name("rustc check".into())
        .spawn(move || results(&project))
        .expect("failed to spawn rustc check thread");
    Pending(Some(handle))
}

/// Start building `project`, and running it unless `expect` says not to.
pub fn spawn_expecting(project: Project, expect: &Expect) -> Pending {
    spawn(Project {
        run: !matches!(expect, Expect::Skip(_)),
        ..project
    })
}

fn root_dir() -> PathBuf {
    Path::new(env!("CARGO_TARGET_TMPDIR")).join("rustc_check")
}

#[derive(Serialize, Deserialize)]
struct CacheEntry {
    /// Compared on a hit, so that a hash collision cannot hand out the wrong result.
    project: Project,
    results: Vec<BinResult>,
}

static EXECUTED: AtomicU64 = AtomicU64::new(0);
static CACHED: AtomicU64 = AtomicU64::new(0);

/// Record one more check, and rewrite the statistics file: there is no hook to do it once
/// at the end of the test run.
fn count(counter: &AtomicU64) {
    static WRITE: Mutex<()> = Mutex::new(());
    counter.fetch_add(1, Ordering::Relaxed);
    let _guard = WRITE.lock().unwrap_or_else(|poison| poison.into_inner());
    let text = format!(
        "executed={}\ncached={}\n",
        EXECUTED.load(Ordering::Relaxed),
        CACHED.load(Ordering::Relaxed)
    );
    fs_err::write(root_dir().join("stats.txt"), text).expect("failed to write statistics");
}

/// `rustc -vV` of the toolchain, as part of the cache key.
fn toolchain_version(toolchain: Option<&'static str>) -> String {
    static VERSIONS: Mutex<BTreeMap<Option<&'static str>, String>> = Mutex::new(BTreeMap::new());
    let mut versions = VERSIONS.lock().unwrap_or_else(|poison| poison.into_inner());
    versions
        .entry(toolchain)
        .or_insert_with(|| {
            let mut command = tool("rustc", toolchain);
            command.arg("-vV").current_dir(root_dir());
            let output = command.output().expect("failed to run rustc");
            assert!(
                output.status.success(),
                "`rustc -vV` failed for toolchain {toolchain:?}: {}\n\
                a missing nightly is installed with \
                `rustup toolchain install {NIGHTLY_TOOLCHAIN} --profile minimal`",
                String::from_utf8_lossy(&output.stderr)
            );
            String::from_utf8(output.stdout).expect("non-utf8 rustc version")
        })
        .clone()
}

/// `name` of the given toolchain, or of the one the repository pins.
fn tool(name: &str, toolchain: Option<&str>) -> Command {
    let mut command = if let Some(toolchain) = toolchain {
        let mut command = Command::new("rustup");
        command.args(["run", toolchain, name]);
        command
    } else {
        Command::new(name)
    };
    // Whatever configures the build of rintr itself has no say in these.
    for variable in [
        "RUSTFLAGS",
        "CARGO_ENCODED_RUSTFLAGS",
        "CARGO_BUILD_TARGET",
        "RUSTC_WRAPPER",
        "RUSTC_WORKSPACE_WRAPPER",
    ] {
        command.env_remove(variable);
    }
    if toolchain.is_some() {
        command.env_remove("RUSTUP_TOOLCHAIN");
    }
    command
}

fn results(project: &Project) -> Vec<BinResult> {
    static INIT: Once = Once::new();
    INIT.call_once(|| {
        fs_err::create_dir_all(root_dir().join("cache")).expect("failed to create cache dir");
        // Projects that an interrupted run left behind.
        let _ = fs_err::remove_dir_all(root_dir().join("work"));
        fs_err::create_dir_all(root_dir().join("work")).expect("failed to create work dir");
        let _ = fs_err::remove_file(root_dir().join("stats.txt"));
    });

    let mut hasher = DefaultHasher::new();
    CACHE_VERSION.hash(&mut hasher);
    toolchain_version(project.toolchain()).hash(&mut hasher);
    project.hash(&mut hasher);
    let hash = hasher.finish();

    let cache_path = root_dir().join("cache").join(format!("{hash:016x}.json"));
    if let Ok(text) = fs_err::read_to_string(&cache_path)
        && let Ok(entry) = serde_json::from_str::<CacheEntry>(&text)
        && &entry.project == project
    {
        // Mark the entry as used, so that the ones no test asks for any more can be told apart.
        if let Ok(file) = fs_err::File::open(&cache_path) {
            let _ = file.set_modified(std::time::SystemTime::now());
        }
        count(&CACHED);
        return entry.results;
    }

    static NEXT: AtomicU64 = AtomicU64::new(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let dir = root_dir().join("work").join(format!("{hash:016x}-{n}"));
    let results = build_and_run(project, &dir);
    let _ = fs_err::remove_dir_all(&dir);

    let entry = CacheEntry {
        project: project.clone(),
        results,
    };
    // Written aside and moved into place: another test may be caching the same project.
    let temporary_path = cache_path.with_extension(format!("{n}.tmp"));
    fs_err::write(&temporary_path, serde_json::to_string(&entry).unwrap())
        .expect("failed to write cache entry");
    fs_err::rename(&temporary_path, &cache_path).expect("failed to write cache entry");
    count(&EXECUTED);
    entry.results
}

fn bin_name(project: &Project, index: usize) -> String {
    if project.bins.len() == 1 {
        MAIN_BIN.to_owned()
    } else {
        format!("p{index}")
    }
}

fn write_project(project: &Project, dir: &Path) {
    let mut manifest = "\
        [package]\n\
        name = \"rustc_check\"\n\
        version = \"0.0.0\"\n\
        edition = \"2024\"\n\
        autobins = false\n\n"
        .to_owned();
    for (index, code) in project.bins.iter().enumerate() {
        let name = bin_name(project, index);
        let path = if project.bins.len() == 1 {
            "main.rs".to_owned()
        } else {
            format!("{name}/main.rs")
        };
        write!(
            manifest,
            "[[bin]]\nname = \"{name}\"\npath = \"{path}\"\n\n"
        )
        .unwrap();
        let path = dir.join(path);
        fs_err::create_dir_all(path.parent().unwrap()).expect("failed to create project dir");
        fs_err::write(path, code).expect("failed to write source");
    }
    if let Some(dep1) = &project.dep1 {
        manifest.push_str("[dependencies]\ndep1 = { path = \"dep1\" }\n\n");
        fs_err::create_dir_all(dir.join("dep1/src")).expect("failed to create project dir");
        fs_err::write(dir.join("dep1/src/lib.rs"), dep1).expect("failed to write source");
        fs_err::write(
            dir.join("dep1/Cargo.toml"),
            "[package]\nname = \"dep1\"\nversion = \"0.0.0\"\nedition = \"2024\"\n",
        )
        .expect("failed to write manifest");
    }
    write!(
        manifest,
        "[profile.dev]\n\
        overflow-checks = {}\n\
        debug = false\n\
        incremental = false\n",
        project.overflow_checks
    )
    .unwrap();
    fs_err::write(dir.join("Cargo.toml"), manifest).expect("failed to write manifest");
}

#[derive(Deserialize)]
struct CargoMessage {
    reason: String,
    target: Option<CargoTarget>,
    message: Option<Diagnostic>,
    executable: Option<PathBuf>,
}

#[derive(Deserialize)]
struct CargoTarget {
    name: String,
}

#[derive(Deserialize)]
struct Diagnostic {
    message: String,
    level: String,
    #[serde(default)]
    spans: Vec<DiagnosticSpan>,
    #[serde(default)]
    children: Vec<Diagnostic>,
    rendered: Option<String>,
}

#[derive(Deserialize)]
struct DiagnosticSpan {
    label: Option<String>,
}

impl Diagnostic {
    fn collect_texts(&self, output: &mut Vec<String>) {
        output.push(self.message.clone());
        output.extend(self.spans.iter().filter_map(|span| span.label.clone()));
        for child in &self.children {
            child.collect_texts(output);
        }
    }
}

fn build_and_run(project: &Project, dir: &Path) -> Vec<BinResult> {
    write_project(project, dir);

    let mut command = tool("cargo", project.toolchain());
    if project.test {
        command.args(["test", "--no-run"]);
    } else {
        // One binary that does not build should not keep the others from being built.
        command.args(["build", "--keep-going"]);
    }
    command
        .args(["--offline", "--message-format=json"])
        .current_dir(dir)
        // A target directory of its own, so that concurrent builds do not wait on each other.
        .env("CARGO_TARGET_DIR", dir.join("target"))
        .stdin(Stdio::null());
    let output = command.output().expect("failed to run cargo");
    let stdout = String::from_utf8(output.stdout).expect("non-utf8 cargo output");

    let mut results = project
        .bins
        .iter()
        .map(|_| BinResult {
            errors: Vec::new(),
            rendered: String::new(),
            built: false,
            run: None,
        })
        .collect::<Vec<_>>();
    let index_of = |target: &Option<CargoTarget>| {
        let name = &target.as_ref()?.name;
        (0..project.bins.len()).find(|index| &bin_name(project, *index) == name)
    };
    let mut executables = BTreeMap::new();
    let mut any_message = false;

    for line in stdout.lines() {
        let Ok(message) = serde_json::from_str::<CargoMessage>(line) else {
            continue;
        };
        any_message = true;
        let index = index_of(&message.target);
        if message.reason == "compiler-artifact" {
            if let (Some(index), Some(executable)) = (index, message.executable) {
                executables.insert(index, executable);
            }
        } else if message.reason == "compiler-message"
            && let Some(diagnostic) = message.message
        {
            if diagnostic.level != "error" || diagnostic.message.starts_with("aborting due to") {
                continue;
            }
            // An error in the dependency fails every binary.
            let affected = if let Some(index) = index {
                index..index + 1
            } else {
                0..results.len()
            };
            for result in &mut results[affected] {
                diagnostic.collect_texts(&mut result.errors);
                result
                    .rendered
                    .push_str(diagnostic.rendered.as_deref().unwrap_or_default());
            }
        }
    }

    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        any_message,
        "cargo produced no messages in {}\nstderr:\n{stderr}",
        dir.display()
    );

    for (index, result) in results.iter_mut().enumerate() {
        let Some(executable) = executables.get(&index) else {
            assert!(
                !result.errors.is_empty(),
                "cargo built no executable for `{}` and reported no errors in {}\nstderr:\n{stderr}",
                bin_name(project, index),
                dir.display()
            );
            continue;
        };
        result.built = true;
        if !project.run {
            continue;
        }
        let output = Command::new(executable)
            .current_dir(dir)
            .stdin(Stdio::null())
            .output()
            .expect("failed to run the built program");
        result.run = Some(Run {
            success: output.status.success(),
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        });
    }
    results
}
