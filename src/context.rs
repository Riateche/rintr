use {
    crate::{
        ALLOC_PACKAGE_ID, CORE_PACKAGE_ID, bail,
        builder::InterpreterConfig,
        builtins::{
            override_builtins, register_compiler_generated_impls, register_language_prelude,
        },
        error::{Context, ErrorLevel, Result, syntax_error},
        execution::{Memory, StackConfig},
        global_caches::GlobalCaches,
        import::resolve_imports,
        init_scopes::init_scopes_for_items,
        macros::expand_macros,
        package::Package,
        package_config::{PackageConfig, PackageDependencyConfig},
        package_id::PackageId,
        packages::{Definitions, Packages},
        parser::parse_tokens,
        register_impls::register_impls,
        scope_path::ScopePath,
    },
    fs_err::PathExt,
    parking_lot::RwLock,
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
    std::{
        fmt::Display,
        hash::{BuildHasher, Hash},
        io::{BufWriter, Write, stdout},
        path::{Path, PathBuf},
        sync::{Arc, mpsc},
    },
    syn::Ident,
    tracing::{error, info, warn},
};

/// What loading a package works on: the packages it can see, with the one being loaded among
/// them and owned exclusively.
///
/// Built by [`InterpreterState`] for one load and dropped afterwards. Executions do not use it.
pub struct LoadContext {
    /// Packages visibile in this load context.
    pub packages: Packages,

    pub memory: Memory,

    /// Private to this load and dropped with it.
    ///
    /// The package being loaded is incomplete until the load finishes, so whatever is
    /// memoized about its items meanwhile can be wrong for good -- `Foo: Clone` asked before
    /// `impl Clone for Foo` is registered. Keeping those entries out of the shared store is
    /// what lets the shared store survive a load.
    pub load_caches: GlobalCaches,

    pub overflow_checks: bool,

    pub cache_dir: Option<PathBuf>,
}

/// State shared by every handle of one [`Interpreter`](crate::Interpreter).
///
/// Everything here is either immutable after construction or internally synchronized, so
/// any number of threads can load packages and run code at once.
pub struct InterpreterInner {
    /// Every published package. A published package is never modified again, except
    /// through its internally synchronized [`PackageCaches`](crate::package::PackageCaches)
    /// -- or by the rare operation that finds it held by nothing else (see
    /// [`Packages::package_mut`]).
    ///
    /// Held only to look packages up or to publish one, never while code is analyzed or run.
    all_packages: RwLock<Packages>,
    /// Packages that every view includes: the language prelude, `core` and `alloc`. The
    /// interpreter itself refers to their items, whether or not a package depends on them.
    base_packages: Vec<PackageId>,
    memory: Memory,
    /// Cache shared across all executions. Loads use a private store instead (see
    /// [`InterpreterInner::instantiations`]).
    global_caches: GlobalCaches,
    overflow_checks: bool,
    cache_dir: Option<PathBuf>,
}

/// Where a running program's output goes.
///
/// This is a capability, not just configuration: an execution that holds one can print, and
/// one that does not, cannot. Const evaluation is given no sink, which is what makes
/// `println!` in a const context an error rather than a side effect at resolution time.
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

impl LoadContext {
    /// Narrow this context to what item resolution and later stages may use.
    pub fn definitions(&self) -> Definitions<'_> {
        Definitions::new(
            &self.packages,
            &self.memory,
            StackConfig::default(),
            &self.load_caches,
        )
    }
}

impl std::fmt::Debug for LoadContext {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("InterpreterContext").finish_non_exhaustive()
    }
}

fn init_cache_dir() -> Result<PathBuf> {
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

impl LoadContext {
    pub fn new(config: InterpreterConfig) -> Result<Self> {
        let cache_dir = if config.enable_cache {
            config.cache_dir.or_else(|| {
                init_cache_dir()
                    .inspect_err(|error| {
                        error!(?error, "failed to initialize cache");
                    })
                    .ok()
            })
        } else {
            None
        };

        let mut context = LoadContext {
            packages: Packages::new(),
            memory: Memory::new(),
            load_caches: GlobalCaches::default(),
            overflow_checks: config.overflow_checks,
            cache_dir: cache_dir.clone(),
        };

        register_language_prelude(&mut context)?;

        context.load_crate(
            PackageConfig {
                package_id: CORE_PACKAGE_ID.clone(),
                crate_name: Ident::new("core", Span::call_site()),
                overflow_checks: config.overflow_checks,
                test: false,
                borrow_check: false,
                dependencies: Default::default(),
            },
            "core.rs",
            rintr_bundle::CORE_SRC,
            config.enable_cache,
        )?;
        let core_dep = context
            .packages
            .package_as_dependency_config(&CORE_PACKAGE_ID)?;
        context.load_crate(
            PackageConfig {
                package_id: ALLOC_PACKAGE_ID.clone(),
                crate_name: Ident::new("alloc", Span::call_site()),
                overflow_checks: config.overflow_checks,
                test: false,
                borrow_check: false,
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

    /// Where the loaded form of this package is cached on disk, if the cache is in use.
    #[cfg(not(target_family = "wasm"))]
    fn cache_file_path(&self, config: &PackageConfig, digest: &Digest) -> Option<PathBuf> {
        let cache_dir = self.cache_dir.as_ref()?;
        // No need to bump on every change before the first release.
        // We'll start bumping it later.
        let file_name = format!(
            "{}_{}_v1.package.postcard",
            slug::slugify(config.package_id.id()),
            digest
        );
        Some(cache_dir.join(file_name))
    }

    /// There is no file system to cache packages in on wasm.
    #[cfg(target_family = "wasm")]
    fn cache_file_path(&self, _config: &PackageConfig, _digest: &Digest) -> Option<PathBuf> {
        None
    }

    pub fn load_crate(
        &mut self,
        config: PackageConfig,
        file_name: &str,
        content: &str,
        use_cache: bool,
    ) -> Result<()> {
        if self.packages.has_package(&config.package_id) {
            bail!(
                ErrorLevel::Detailed,
                "package {} already exists",
                config.package_id.display()
            );
        }

        let digest = Digest::of((&config, file_name, content));
        let cache_file_path = if use_cache {
            self.cache_file_path(&config, &digest)
        } else {
            None
        };
        if let Some(path) = &cache_file_path {
            match load_package_from_cache(path) {
                Ok(Some(package)) => {
                    self.packages.add_package(Arc::new(package))?;
                    self.load_caches.clear();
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
        }

        let mut ast = parse_source_code(file_name, content)?;
        expand_macros(&mut ast)?;

        let package = Package::new(config.clone(), Some(digest))?;
        self.packages.add_package(Arc::new(package))?;
        self.load_parsed_file(&config.package_id.root_scope_path(), ast)?;
        if let Some(cache_file_path) = cache_file_path {
            let package = self.packages.package(&config.package_id)?;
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
        self.load_caches.clear();
        result
    }

    fn load_parsed_file_inner(&mut self, scope_path: &ScopePath, ast: syn::File) -> Result<()> {
        // Scope initialization collects the `impl` blocks it found, each with the scope
        // created for it, so registration does not re-derive them from the syntax.
        init_scopes_for_items(self, scope_path, ast.items)?;
        resolve_imports(self, scope_path.package_id())?;
        let impls = self
            .packages
            .take_pending_impl_blocks(scope_path.package_id())?;
        register_impls(self, &impls)?;
        Ok(())
    }
}

impl InterpreterInner {
    pub fn new(config: InterpreterConfig) -> Result<Self> {
        let LoadContext {
            packages,
            memory,
            load_caches: instantiations,
            overflow_checks,
            cache_dir,
        } = LoadContext::new(config)?;
        // What construction memoized was computed while `core` and `alloc` were still being
        // set up, and the builtin overrides have patched definitions since.
        let shared_caches = GlobalCaches::default();
        instantiations.move_retained_into(&shared_caches);
        Ok(Self {
            base_packages: packages.ids().cloned().collect(),
            all_packages: RwLock::new(packages),
            memory,
            global_caches: shared_caches,
            overflow_checks,
            cache_dir,
        })
    }

    /// Context for a load that sees `visible_packages`.
    fn start_load(&self, visible_packages: Packages) -> LoadContext {
        LoadContext {
            packages: visible_packages,
            memory: self.memory.clone(),
            load_caches: GlobalCaches::default(),
            overflow_checks: self.overflow_checks,
            cache_dir: self.cache_dir.clone(),
        }
    }

    /// End a load: keep what must outlive it and return the packages it worked on.
    fn finish_load(&self, context: LoadContext) -> Packages {
        context.load_caches.move_retained_into(&self.global_caches);
        context.packages
    }

    /// The packages an execution of `package_id` can see.
    pub fn view(&self, package_id: &PackageId) -> Result<Packages> {
        self.all_packages
            .read()
            .view(&self.base_packages, [package_id])
    }

    /// Narrow `view` to what item resolution and execution may use.
    pub fn definitions<'a>(
        &'a self,
        view: &'a Packages,
        stack_config: StackConfig,
    ) -> Definitions<'a> {
        Definitions::new(view, &self.memory, stack_config, &self.global_caches)
    }

    pub fn overflow_checks(&self) -> bool {
        self.overflow_checks
    }

    pub fn has_package(&self, package_id: &PackageId) -> bool {
        self.all_packages.read().has_package(package_id)
    }

    pub fn package_as_dependency_config(
        &self,
        package_id: &PackageId,
    ) -> Result<PackageDependencyConfig> {
        self.all_packages
            .read()
            .package_as_dependency_config(package_id)
    }

    /// Load and register a package.
    ///
    /// Concurrent loads and executions are fine. Nothing memoized is dropped: the shared store
    /// only holds results about registered packages, and a package that is registered can't
    /// change what a lookup that names only other packages finds -- lookups go to the packages
    /// that own the types and traits they name.
    pub fn load_crate(
        &self,
        config: PackageConfig,
        file_name: &str,
        content: &str,
        use_cache: bool,
    ) -> Result<()> {
        let package_id = config.package_id.clone();
        let view = {
            let registry = self.all_packages.read();
            if registry.has_package(&package_id) {
                bail!(
                    ErrorLevel::Detailed,
                    "package {} already exists",
                    package_id.display()
                );
            }
            registry.view(
                &self.base_packages,
                config.dependencies.values().map(|d| &d.package_id),
            )?
        };
        let mut context = self.start_load(view);
        let result = context.load_crate(config, file_name, content, use_cache);
        let mut view = self.finish_load(context);
        // On failure the half-loaded package is dropped with the view.
        result?;
        let package = view.take_package(&package_id)?;
        self.all_packages.write().add_package(package)
    }

    pub fn add_package(&self, package: Arc<Package>) -> Result<()> {
        self.all_packages.write().add_package(package)
    }

    /// Remove a package that no other package depends on.
    ///
    /// Executions that are already running keep the package until they finish.
    pub fn remove_package(&self, package_id: &PackageId) -> Result<()> {
        if self.base_packages.contains(package_id) {
            bail!(
                ErrorLevel::Detailed,
                "cannot remove built-in package {}",
                package_id.display()
            );
        }
        self.all_packages.write().remove_package(package_id)?;
        // An entry in a global cache can name a package that is no longer loaded.
        self.global_caches.clear();
        Ok(())
    }

    /// Fails if anything else holds the dependant package, such as a running execution.
    pub fn add_dependency(
        &self,
        dependant: &PackageId,
        dependency: &PackageId,
        dependency_crate_name: &str,
    ) -> Result<()> {
        self.all_packages
            .write()
            .add_dependency(dependant, dependency, dependency_crate_name)?;
        // What the dependant can see has changed.
        self.global_caches.clear();
        Ok(())
    }

    /// Load more code into a published package.
    ///
    /// Fails if anything else holds the package, such as a running execution.
    pub fn load_str_from_source(
        &self,
        scope_path: &ScopePath,
        name: &str,
        content: &str,
    ) -> Result<()> {
        let package_id = scope_path.package_id();
        // Held throughout, so that nothing can start using the package while it changes.
        let mut registry = self.all_packages.write();
        let package = registry.take_package(package_id)?;
        let result = (|| {
            let mut view = registry.view(
                &self.base_packages,
                package.dependencies().values().map(|d| &d.package_id),
            )?;
            view.add_package(Arc::clone(&package))?;
            Ok(view)
        })();
        let mut view = match result {
            Ok(view) => view,
            Err(error) => {
                registry.add_package(package)?;
                return Err(error);
            }
        };
        drop(package);
        let mut context = self.start_load(view);
        let result = context.load_str_from_source(scope_path, name, content);
        view = self.finish_load(context);
        registry.add_package(view.take_package(package_id)?)?;
        // The package's own items have changed.
        self.global_caches.clear();
        result
    }
}

const fn assert_send_sync<T: Send + Sync>() {}
const _: () = assert_send_sync::<InterpreterInner>();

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
