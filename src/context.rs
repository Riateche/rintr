use {
    crate::{
        ALLOC_PACKAGE_ID, CORE_PACKAGE_ID, bail,
        builder::InterpreterConfig,
        builtins::{
            override_builtins, register_compiler_generated_impls, register_language_prelude,
        },
        error::{Context, ErrorLevel, Result, syntax_error},
        execution::{Memory, StackConfig},
        import::resolve_imports,
        init_scopes::init_scopes_for_items,
        instantiations::Instantiations,
        macros::expand_macros,
        package::Package,
        package_config::PackageConfig,
        package_id::{DEFAULT_PACKAGE_ID, PackageId},
        packages::{Definitions, Packages},
        parser::parse_tokens,
        register_impls::register_impls,
        scope_path::ScopePath,
    },
    fs_err::PathExt,
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
    slug::slugify,
    std::{
        fmt::Display,
        hash::{BuildHasher, Hash},
        io::{BufWriter, Write, stdout},
        path::{Path, PathBuf},
        sync::mpsc,
    },
    syn::Ident,
    tracing::{error, info, warn},
};

pub struct InterpreterContext {
    pub scopes: Packages,
    #[expect(dead_code, reason = "may be useful later")]
    pub package_id: PackageId,

    pub memory: Memory,

    pub instantiations: Instantiations,

    /// How much room a program gets to run in. The stack itself belongs to the execution,
    /// not to the interpreter -- see [`Stack`](crate::execution::Stack).
    pub stack_config: StackConfig,

    pub overflow_checks: bool,

    /// Whether `core`'s UB precondition checks run. Reached through the
    /// `core::intrinsics::ub_checks` override, which both of `core`'s gates bottom out in.
    pub ub_checks: bool,

    pub cache_dir: Option<PathBuf>,

    pub stdout: StdoutSink,
}

/// Where a running program's output goes.
///
/// This is a capability, not just configuration: an execution that holds one can print, and
/// one that does not, cannot. Const evaluation is given no sink, which is what makes
/// `println_old!` in a const context an error rather than a side effect at resolution time.
#[derive(Debug, Default)]
pub struct StdoutSink {
    pub capture: bool,
    pub sender: Option<mpsc::SyncSender<Vec<u8>>>,
}

impl StdoutSink {
    pub fn print(&self, data: impl AsRef<[u8]>) -> Result<()> {
        if let Some(sender) = &self.sender
            && self.capture
        {
            sender
                .send(data.as_ref().to_vec())
                .context(ErrorLevel::Detailed, "failed to send captured stdout")?;
        } else {
            stdout()
                .write_all(data.as_ref())
                .context(ErrorLevel::Detailed, "failed to write to stdout")?;
            stdout()
                .flush()
                .context(ErrorLevel::Detailed, "failed to flush stdout")?;
        }
        Ok(())
    }
}

impl InterpreterContext {
    /// Narrow this context to what item resolution and later stages may use.
    pub fn definitions(&self) -> Definitions<'_> {
        Definitions::new(
            &self.scopes,
            &self.memory,
            self.stack_config,
            &self.instantiations,
        )
    }

    pub fn remove_package(&mut self, package_id: &PackageId) -> Result<()> {
        self.scopes.remove_package(package_id)?;
        // Instantiation keys are global (see [`Instantiations`]), so an entry can name a package
        // that is no longer loaded.
        self.instantiations.clear();
        Ok(())
    }
}

impl std::fmt::Debug for InterpreterContext {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("InterpreterContext").finish_non_exhaustive()
    }
}

fn init_config_dir() -> Result<PathBuf> {
    let dir = dirs::cache_dir()
        .context(
            ErrorLevel::Detailed,
            "failed to determine cache dir location",
        )?
        .join("rintr");
    fs_err::create_dir_all(&dir)
        .context(ErrorLevel::Detailed, "failed to create cache directory")?;
    Ok(dir)
}

impl InterpreterContext {
    pub fn new(config: InterpreterConfig) -> Result<Self> {
        let cache_dir = if config.enable_cache {
            config.cache_dir.or_else(|| {
                init_config_dir()
                    .inspect_err(|error| {
                        error!(?error, "failed to initialize cache");
                    })
                    .ok()
            })
        } else {
            None
        };

        let mut context = InterpreterContext {
            scopes: Packages::new(),
            memory: Memory::new(),
            instantiations: Instantiations::default(),
            stack_config: StackConfig::default(),
            package_id: DEFAULT_PACKAGE_ID.clone(),
            overflow_checks: config.overflow_checks,
            ub_checks: config.ub_checks,
            cache_dir: cache_dir.clone(),
            stdout: StdoutSink {
                capture: config.capture_stdout,
                sender: config.stdout_sender,
            },
        };

        register_language_prelude(&mut context)?;

        context.load_crate(
            PackageConfig {
                package_id: CORE_PACKAGE_ID.clone(),
                crate_name: Ident::new("core", Span::call_site()),
                overflow_checks: config.overflow_checks,
                test: false,
                dependencies: Default::default(),
            },
            "core.rs",
            rintr_bundle::CORE_SRC,
            config.enable_cache,
        )?;
        let core_dep = context
            .scopes
            .package_as_dependency_config(&CORE_PACKAGE_ID)?;
        context.load_crate(
            PackageConfig {
                package_id: ALLOC_PACKAGE_ID.clone(),
                crate_name: Ident::new("alloc", Span::call_site()),
                overflow_checks: config.overflow_checks,
                test: false,
                dependencies: [("core".into(), core_dep)].into_iter().collect(),
            },
            "alloc.rs",
            rintr_bundle::ALLOC_SRC,
            config.enable_cache,
        )?;

        register_compiler_generated_impls(&mut context)?;
        override_builtins(&mut context, config.overflow_checks, config.ub_checks)?;

        Ok(context)
    }

    pub fn load_crate(
        &mut self,
        config: PackageConfig,
        file_name: &str,
        content: &str,
        use_cache: bool,
    ) -> Result<()> {
        if self.scopes.has_package(&config.package_id) {
            bail!(
                ErrorLevel::Detailed,
                "package {} already exists",
                config.package_id.display()
            );
        }

        let digest = Digest::of((&config, file_name, content));
        let cache_file_path = if let Some(cache_dir) = &self.cache_dir
            && use_cache
        {
            // No need to bump on every change before the first release.
            // We'll start bumping it later.
            let file_name = format!(
                "{}_{}_v1.package.postcard",
                slugify(config.package_id.id()),
                digest
            );
            let path = cache_dir.join(file_name);
            match load_package_from_cache(&path) {
                Ok(Some(package)) => {
                    self.scopes.add_package(package)?;
                    self.instantiations.clear();
                    return Ok(());
                }
                Ok(None) => {}
                Err(error) => {
                    warn!(
                        ?error,
                        "failed to load package {} from cache file {}",
                        config.package_id.display(),
                        path.display()
                    );
                }
            }
            Some(path)
        } else {
            None
        };

        let mut ast = parse_source_code(file_name, content)?;
        expand_macros(&mut ast)?;

        let package = Package::new(config.clone(), Some(digest))?;
        self.scopes.add_package(package)?;
        self.load_parsed_file(&config.package_id.root_scope_path(), ast)?;
        if let Some(cache_file_path) = cache_file_path {
            let package = self.scopes.package(&config.package_id)?;
            if let Err(error) = save_package_to_cache(package, &cache_file_path) {
                warn!(
                    ?error,
                    "failed to save package {} to cache file {}",
                    config.package_id.display(),
                    cache_file_path.display()
                );
            }
        }
        Ok(())
    }

    pub fn load_str_from_source(
        &mut self,
        scope_path: &ScopePath,
        name: &str,
        content: &str,
    ) -> Result<()> {
        let tokens = parse_tokens(name, content)?;
        let mut ast: syn::File =
            syn::parse2(tokens).map_err(|e| syntax_error(&e, ErrorLevel::Detailed))?;
        expand_macros(&mut ast)?;
        self.load_parsed_file(scope_path, ast)
    }

    fn load_parsed_file(&mut self, scope_path: &ScopePath, ast: syn::File) -> Result<()> {
        let result = self.load_parsed_file_inner(scope_path, ast);
        // Clear cache that is potentially no longer up to date.
        self.instantiations.clear();
        result
    }

    fn load_parsed_file_inner(&mut self, scope_path: &ScopePath, ast: syn::File) -> Result<()> {
        // Scope initialization collects the `impl` blocks it found, each with the scope
        // created for it, so registration does not re-derive them from the syntax.
        init_scopes_for_items(self, scope_path, ast.items)?;
        resolve_imports(self, scope_path.package_id())?;
        let impls = self
            .scopes
            .take_pending_impl_blocks(scope_path.package_id())?;
        register_impls(self, &impls)?;
        Ok(())
    }

    pub fn add_package(&mut self, package: Package) -> Result<()> {
        self.scopes.add_package(package)?;
        // Clear cache that is potentially no longer up to date.
        self.instantiations.clear();
        Ok(())
    }

    pub fn add_dependency(
        &mut self,
        dependant: &PackageId,
        dependency: &PackageId,
        dependency_crate_name: &str,
    ) -> Result<()> {
        self.scopes
            .add_dependency(dependant, dependency, dependency_crate_name)?;
        // Clear cache that is potentially no longer up to date.
        self.instantiations.clear();
        Ok(())
    }

    /// Print interpreter output (test harness progress, failure reports).
    ///
    /// Program output does not go through here -- it goes through the
    /// [`StdoutSink`](crate::context::StdoutSink) an execution holds, if it holds one.
    pub fn print_to_stdout(&self, data: impl AsRef<[u8]>) -> Result<()> {
        self.stdout.print(data)
    }
}

const fn assert_send<T: Send>() {}
const _: () = assert_send::<InterpreterContext>();

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Digest(u64);

impl Display for Digest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:016x}", self.0)
    }
}

impl Digest {
    pub fn of(data: impl Hash) -> Self {
        let hash = foldhash::fast::FixedState::default().hash_one(&data);
        Digest(hash)
    }
}

fn load_package_from_cache(file_path: &Path) -> Result<Option<Package>> {
    if !file_path
        .fs_err_try_exists()
        .context(ErrorLevel::Detailed, "failed to check cache file")?
    {
        return Ok(None);
    }
    // TODO: use mmap
    let content =
        fs_err::read(file_path).context(ErrorLevel::Detailed, "failed to read cache file")?;
    let package = postcard::from_bytes::<Package>(&content)
        .context(ErrorLevel::Detailed, "failed to decode cached package")?;
    info!("loaded package {} from cache", package.id().display());

    Ok(Some(package))
}

fn save_package_to_cache(package: &Package, file_path: &Path) -> Result<()> {
    let mut writer = BufWriter::new(
        fs_err::File::create(file_path)
            .context(ErrorLevel::Detailed, "failed to create cache file")?,
    );
    postcard::to_io(package, &mut writer)
        .context(ErrorLevel::Detailed, "failed to encode package for cache")?;
    writer
        .flush()
        .context(ErrorLevel::Detailed, "failed to flush cache file")?;
    writer
        .get_mut()
        .sync_all()
        .context(ErrorLevel::Detailed, "operation failed")?;
    info!("saved package {} to cache", package.id().display());
    Ok(())
}

fn parse_source_code(name: &str, content: &str) -> Result<syn::File> {
    let tokens = parse_tokens(name, content)?;
    syn::parse2(tokens).map_err(|e| syntax_error(&e, ErrorLevel::Detailed))
}
