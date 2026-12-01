use {
    clap::Parser,
    proc_macro2::Span,
    rintr::{
        ALLOC_PACKAGE_ID, CORE_PACKAGE_ID, Context, DEFAULT_PACKAGE_ID, ErrorLevel,
        ExecutionOptions, Interpreter, PackageConfig, Result,
    },
    std::{panic::resume_unwind, path::PathBuf, thread},
    syn::Ident,
    tracing::level_filters::LevelFilter,
    tracing_subscriber::EnvFilter,
};

/// The interpreter spends most of its startup inside the allocator: loading `core` and `alloc`
/// makes millions of small, short-lived allocations for `syn` AST nodes, and glibc's `malloc`
/// handles that pattern poorly -- it is worth ~24% of startup here. Lives in the binary rather
/// than the library so that embedders keep their own choice of allocator.
#[global_allocator]
static ALLOC: mimalloc::MiMalloc = mimalloc::MiMalloc;

#[derive(Debug, Parser)]
struct Cli {
    file: PathBuf,
}

/// Stack for the thread the interpreter runs on. Loading `core` and `alloc` recurses deeply
/// enough to overflow the default main thread stack in a debug build.
const STACK_SIZE: usize = 64 * 1024 * 1024;

fn main() -> Result<()> {
    let cli = Cli::parse();

    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::builder()
                .with_default_directive(LevelFilter::INFO.into())
                .from_env()
                .expect("invalid RUST_LOG env var"),
        )
        .init();

    let handle = thread::Builder::new()
        .stack_size(STACK_SIZE)
        .spawn(move || run(&cli))
        .context(
            ErrorLevel::Detailed,
            "failed to spawn the interpreter thread",
        )?;
    handle.join().unwrap_or_else(|panic| resume_unwind(panic))
}

fn run(cli: &Cli) -> Result<()> {
    let interpreter = Interpreter::builder().set_cache_enabled(false).build()?;

    let code = fs_err::read_to_string(&cli.file)
        .context(ErrorLevel::Detailed, "failed to read source file")?;
    let core_dependency_config = interpreter.package_as_dependency_config(&CORE_PACKAGE_ID)?;
    let alloc_dependency_config = interpreter
        .package_as_dependency_config(&ALLOC_PACKAGE_ID)?
        .without_extern_prelude();
    interpreter.load_package(
        PackageConfig {
            package_id: DEFAULT_PACKAGE_ID.clone(),
            crate_name: Ident::new(DEFAULT_PACKAGE_ID.display(), Span::call_site()),
            overflow_checks: false,
            test: false,
            dependencies: [
                ("core".to_owned(), core_dependency_config),
                ("alloc".to_owned(), alloc_dependency_config),
            ]
            .into_iter()
            .collect(),
        },
        &cli.file.display().to_string(),
        &code,
        false,
    )?;
    interpreter.execute_entry_point(&DEFAULT_PACKAGE_ID, &ExecutionOptions::default())?;
    Ok(())
}
