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
//! The same job checks that every program is formatted as `rustfmt` formats it, unless it
//! cannot be parsed.
//!
//! Set `RINTR_TEST_RUSTC=0` to turn this off.

use {
    serde::{Deserialize, Serialize},
    std::{
        collections::BTreeMap,
        fmt::Write as _,
        hash::{DefaultHasher, Hash, Hasher},
        io::Write as _,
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
/// CI installs the one this file names.
pub const NIGHTLY_TOOLCHAIN: &str = include_str!("nightly-toolchain").trim_ascii();

/// Bumped whenever a change to this module makes cached results stale.
const CACHE_VERSION: u32 = 3;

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
    /// It rejects the program as well.
    CompileError(Texts),
    /// It compiles the program.
    Compiles(RunExpect),
}

/// What is expected of the run of a program `rustc` compiles.
#[derive(Debug, Clone)]
pub enum RunExpect {
    /// The program is not run: it has undefined behaviour, or fails on a limit only the
    /// interpreter has.
    Skip,
    /// It succeeds: the error is a limitation of rintr. Each of these texts is contained in
    /// what the program prints.
    Ok(Vec<String>),
    /// It fails.
    Fail(Texts),
}

/// How a failure of `rustc`, or of the program it built, is recognized.
#[derive(Debug, Clone)]
pub enum Texts {
    /// By the main message of the error rintr fails with: a compiler error has exactly that
    /// message, or the failed program prints it.
    SameAsRintr,
    /// Each of these texts is contained in a message or a label of the compiler's errors,
    /// or in what the failed program prints.
    Contains(Vec<String>),
}

fn owned(texts: &[&str]) -> Vec<String> {
    texts.iter().map(|text| (*text).to_owned()).collect()
}

impl Expect {
    /// `rustc` rejects the program, and its errors contain each of `texts`.
    pub fn compile_error(texts: &[&str]) -> Self {
        Self::CompileError(Texts::Contains(owned(texts)))
    }

    /// `rustc` rejects the program with the message rintr does.
    pub fn compile_fail() -> Self {
        Self::CompileError(Texts::SameAsRintr)
    }

    /// The program builds and runs successfully, and prints each of `texts`.
    pub fn ok(texts: &[&str]) -> Self {
        Self::Compiles(RunExpect::Ok(owned(texts)))
    }

    /// The program builds, and is not run.
    pub fn run_skip() -> Self {
        Self::Compiles(RunExpect::Skip)
    }

    /// The program builds and fails with the message rintr does.
    pub fn run_fail() -> Self {
        Self::Compiles(RunExpect::Fail(Texts::SameAsRintr))
    }

    /// The program builds and fails, and prints each of `texts`.
    pub fn run_error(texts: &[&str]) -> Self {
        Self::Compiles(RunExpect::Fail(Texts::Contains(owned(texts))))
    }
}

/// The `rustc: ..` argument of `assert_error!`, as an [`Expect`].
#[macro_export]
macro_rules! rustc_expect {
    (fail) => {
        $crate::rustc::Expect::compile_fail()
    };
    (ok) => {
        $crate::rustc::Expect::ok(&[])
    };
    ({ compile: ok, run: ok $(,)? }) => {
        $crate::rustc::Expect::ok(&[])
    };
    ({ compile: ok, run: ok, run_output: $output:tt $(,)? }) => {
        $crate::rustc::Expect::ok($crate::rustc_texts!($output))
    };
    ({ compile: ok, run: skip $(,)? }) => {
        $crate::rustc::Expect::run_skip()
    };
    ({ compile: ok, run: fail $(,)? }) => {
        $crate::rustc::Expect::run_fail()
    };
    ({ compile: ok, run: fail, run_output: $output:tt $(,)? }) => {
        $crate::rustc::Expect::run_error($crate::rustc_texts!($output))
    };
    ({ compile: $compile:tt $(,)? }) => {
        $crate::rustc_expect!($compile)
    };
    ($texts:tt) => {
        $crate::rustc::Expect::compile_error($crate::rustc_texts!($texts))
    };
}

/// One text or several, as a slice.
#[macro_export]
macro_rules! rustc_texts {
    ([$($text:literal),+ $(,)?]) => {
        &[$($text),+]
    };
    ($text:literal) => {
        &[$text]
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
    /// Build the programs. Otherwise only their formatting is checked.
    pub build: bool,
}

impl Project {
    pub fn new(code: &str) -> Self {
        Self {
            bins: vec![code.to_owned()],
            dep1: None,
            overflow_checks: false,
            test: false,
            run: true,
            build: true,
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
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct BinResult {
    /// The program as `rustfmt` formats it, if that is not how it is written. A source that
    /// cannot be parsed is not checked.
    pub misformatted: Option<Misformatted>,
    /// Messages of the compiler's errors.
    pub messages: Vec<String>,
    /// Messages and labels of the compiler's errors, notes and suggestions included.
    pub errors: Vec<String>,
    /// The errors as the compiler prints them.
    pub rendered: String,
    pub built: bool,
    /// The run of the binary, if it was built and the project asked for it to be run.
    pub run: Option<Run>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Misformatted {
    pub code: String,
    pub formatted: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Run {
    pub success: bool,
    pub stdout: String,
    pub stderr: String,
}

/// The first line of a rintr error, without the `Error: ` it starts with.
fn main_message(rintr_error: &str) -> &str {
    let line = rintr_error.lines().next().unwrap_or_default();
    line.strip_prefix("Error: ").unwrap_or(line)
}

impl Run {
    fn prints(&self, text: &str) -> bool {
        self.stdout.contains(text) || self.stderr.contains(text)
    }
}

impl BinResult {
    /// The program has to be formatted as `rustfmt` formats it.
    #[track_caller]
    pub fn check_format(&self) {
        if let Some(misformatted) = &self.misformatted {
            panic!(
                "the code is not formatted as rustfmt formats it\n\
                ---[ Code ]---\n\
                {}\n\
                ---[ Formatted ]---\n\
                {}\n\
                ----------",
                misformatted.code, misformatted.formatted
            );
        }
    }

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
        self.check_format();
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
        self.check_format();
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
        self.check_format();
        let main_message = main_message(rintr_error);
        let problem = match expect {
            Expect::CompileError(texts) => {
                if self.built {
                    Some("expected rustc to reject the program".to_owned())
                } else {
                    match texts {
                        Texts::SameAsRintr => {
                            let found = self.messages.iter().any(|message| message == main_message);
                            (!found).then(|| {
                                format!("rustc has no error with the message {main_message:?}")
                            })
                        }
                        Texts::Contains(texts) => {
                            let missing = texts
                                .iter()
                                .filter(|text| {
                                    !self.errors.iter().any(|error| error.contains(*text))
                                })
                                .collect::<Vec<_>>();
                            (!missing.is_empty())
                                .then(|| format!("the errors of rustc do not contain {missing:?}"))
                        }
                    }
                }
            }
            Expect::Compiles(run_expect) => self.check_run(run_expect, main_message),
        };
        if let Some(problem) = problem {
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

    /// What is wrong with the run of the program, if anything.
    fn check_run(&self, expect: &RunExpect, main_message: &str) -> Option<String> {
        if !self.built {
            return Some("expected rustc to compile the program".to_owned());
        }
        let missing = |run: &Run, texts: &[String]| {
            let missing = texts
                .iter()
                .filter(|text| !run.prints(text))
                .collect::<Vec<_>>();
            (!missing.is_empty())
                .then(|| format!("the output of the program does not contain {missing:?}"))
        };
        match expect {
            RunExpect::Skip => None,
            RunExpect::Ok(texts) => {
                let run = self.run.as_ref().expect("the program was not run");
                if run.success {
                    missing(run, texts)
                } else {
                    Some("expected the program to succeed".to_owned())
                }
            }
            RunExpect::Fail(texts) => {
                let run = self.run.as_ref().expect("the program was not run");
                if run.success {
                    Some("expected the program to fail".to_owned())
                } else {
                    match texts {
                        Texts::SameAsRintr => {
                            let text = run_message(main_message);
                            (!run.prints(text)).then(|| {
                                format!("the output of the program does not contain {text:?}")
                            })
                        }
                        Texts::Contains(texts) => missing(run, texts),
                    }
                }
            }
        }
    }
}

/// The message a program rintr reports as panicked is expected to print.
fn run_message(main_message: &str) -> &str {
    main_message
        .strip_prefix("panicked: ")
        .unwrap_or(main_message)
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
        run: !matches!(expect, Expect::Compiles(RunExpect::Skip)),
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
    // The stable toolchain formats every program.
    toolchain_version(None).hash(&mut hasher);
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

/// `code` as `rustfmt` formats it, if that is not how it is written and it can be parsed.
fn misformatted(code: &str, dir: &Path) -> Option<Misformatted> {
    let mut command = tool("rustfmt", None);
    command
        .args(["--edition", "2024", "--emit", "stdout"])
        .current_dir(dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let mut child = command.spawn().expect("failed to run rustfmt");
    // It reads all of its input before it writes anything.
    child
        .stdin
        .take()
        .expect("missing stdin")
        .write_all(code.as_bytes())
        .expect("failed to write to rustfmt");
    let output = child.wait_with_output().expect("failed to run rustfmt");
    if !output.status.success() {
        return None;
    }
    let formatted = String::from_utf8(output.stdout).expect("non-utf8 rustfmt output");
    (formatted != code).then(|| Misformatted {
        code: code.to_owned(),
        formatted,
    })
}

fn build_and_run(project: &Project, dir: &Path) -> Vec<BinResult> {
    write_project(project, dir);
    thread::scope(|scope| {
        let formatting = scope.spawn(|| {
            let dep1 = project
                .dep1
                .as_ref()
                .and_then(|code| misformatted(code, dir));
            project
                .bins
                .iter()
                .map(|code| misformatted(code, dir).or_else(|| dep1.clone()))
                .collect::<Vec<_>>()
        });
        let mut results = if project.build {
            build_and_run_bins(project, dir)
        } else {
            project.bins.iter().map(|_| BinResult::default()).collect()
        };
        let formatting = formatting
            .join()
            .unwrap_or_else(|panic| std::panic::resume_unwind(panic));
        for (result, misformatted) in results.iter_mut().zip(formatting) {
            result.misformatted = misformatted;
        }
        results
    })
}

fn build_and_run_bins(project: &Project, dir: &Path) -> Vec<BinResult> {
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
        .map(|_| BinResult::default())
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
                result.messages.push(diagnostic.message.clone());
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
