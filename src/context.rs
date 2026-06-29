use {
    crate::{
        CORE_PACKAGE_ID, Error, ErrorId,
        binding::BindingFrames,
        builder::InterpreterConfig,
        builtins::{builtin_methods, builtin_trait_impls, register_language_prelude},
        bundled,
        executor::{init_scopes_for_items, register_impls},
        import::resolve_imports,
        method::MethodItem,
        operators::WellKnownTraits,
        package::Package,
        package_config::PackageConfig,
        package_id::{DEFAULT_PACKAGE_ID, PackageId},
        scope_path::ScopePath,
        scopes::Scopes,
        span::parse_tokens,
    },
    anyhow::{Context, bail},
    fs_err::PathExt,
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
    slug::slugify,
    std::{
        fmt::Display,
        hash::{BuildHasher, Hash},
        io::{BufWriter, Write, stdout},
        path::{Path, PathBuf},
    },
    syn::Ident,
    tracing::{error, info, warn},
};

pub struct InterpreterContext {
    pub well_known_traits: WellKnownTraits,
    pub scopes: Scopes,
    pub binding_frames: BindingFrames,
    #[expect(dead_code, reason = "may be useful later")]
    pub package_id: PackageId,
    pub default_scope_path: ScopePath,

    pub capture_stdout: bool,
    pub run_tests: bool,
    pub overflow_checks: bool,

    pub cache_dir: Option<PathBuf>,

    pub stdout: Vec<u8>,
}

fn init_config_dir() -> anyhow::Result<PathBuf> {
    let dir = dirs::cache_dir()
        .context("failed to determine cache dir location")?
        .join("rintr");
    fs_err::create_dir_all(&dir)?;
    Ok(dir)
}

impl InterpreterContext {
    pub fn new(config: InterpreterConfig) -> anyhow::Result<Self> {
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

        let package_id = DEFAULT_PACKAGE_ID.clone();
        let default_scope_path = ScopePath::new_package_root(package_id.clone());

        let mut context = InterpreterContext {
            well_known_traits: WellKnownTraits::new(),
            binding_frames: BindingFrames::new(),
            scopes: Scopes::new(),
            package_id: package_id.clone(),
            default_scope_path,
            capture_stdout: config.capture_stdout,
            overflow_checks: config.overflow_checks,
            run_tests: config.run_tests,
            cache_dir: cache_dir.clone(),
            stdout: Vec::new(),
        };

        register_language_prelude(&mut context)?;

        context
            .load_crate(
                &CORE_PACKAGE_ID,
                PackageConfig {
                    package_id: CORE_PACKAGE_ID.clone(),
                    crate_name: Ident::new("core", Span::call_site()),
                    overflow_checks: config.overflow_checks,
                    dependencies: Default::default(),
                },
                &CrateSource::Bundled(bundled::CORE),
                config.enable_cache,
            )
            .expect("failed to load core library");

        let core_dependency_config = context
            .scopes
            .package_as_dependency_config(&CORE_PACKAGE_ID)?;
        context.scopes.add_crate(Package::new(
            PackageConfig {
                package_id: DEFAULT_PACKAGE_ID.clone(),
                crate_name: Ident::new("crate", Span::call_site()),
                overflow_checks: config.overflow_checks,
                dependencies: [("core".to_owned(), core_dependency_config)]
                    .into_iter()
                    .collect(),
            },
            None,
        )?)?;

        // TODO: move to lang or core scope
        for method in builtin_methods() {
            context
                .scopes
                .add_method(&package_id, MethodItem::new_builtin(method))?;
        }
        for trait_impl in builtin_trait_impls(config.overflow_checks) {
            context.scopes.add_trait_impl(&package_id, trait_impl)?;
        }

        Ok(context)
    }

    fn load_crate(
        &mut self,
        package_id: &PackageId,
        config: PackageConfig,
        source: &CrateSource,
        use_cache: bool,
    ) -> anyhow::Result<()> {
        if self.scopes.has_crate(package_id) {
            bail!("package {} already exists", package_id.display());
        }

        let digest = Digest::of((&config, source));
        let cache_file_path = if let Some(cache_dir) = &self.cache_dir
            && use_cache
        {
            let file_name = format!(
                "{}_{}_v1.package.postcard",
                slugify(package_id.id()),
                digest
            );
            let path = cache_dir.join(file_name);
            match load_package_from_cache(&path) {
                Ok(Some(package)) => {
                    self.scopes.add_crate(package)?;
                    return Ok(());
                }
                Ok(None) => {}
                Err(error) => {
                    warn!(
                        ?error,
                        "failed to load package {} from cache file {}",
                        package_id.display(),
                        path.display()
                    );
                }
            }
            Some(path)
        } else {
            None
        };

        let ast = match source {
            CrateSource::SourceCode { file_name, content } => {
                parse_source_code(file_name, content)?
            }
            CrateSource::Bundled(data) => postcard::from_bytes::<syn::File>(data)?,
        };

        let package = Package::new(config, Some(digest))?;
        self.scopes.add_crate(package)?;
        self.load_parsed_file(&package_id.root_scope_path(), &ast)?;
        if let Some(cache_file_path) = cache_file_path {
            let package = self.scopes.package(package_id)?;
            if let Err(error) = save_package_to_cache(package, &cache_file_path) {
                warn!(
                    ?error,
                    "failed to save package {} to cache file {}",
                    package_id.display(),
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
    ) -> anyhow::Result<()> {
        let tokens = parse_tokens(name, content)?;
        let ast: syn::File = syn::parse2(tokens).map_err(|e| {
            Error::single(
                ErrorId::SyntaxError,
                &e.span(),
                e.to_string(),
                "invalid syntax".into(),
            )
        })?;
        self.load_parsed_file(scope_path, &ast)
    }

    fn load_parsed_file(&mut self, scope_path: &ScopePath, ast: &syn::File) -> anyhow::Result<()> {
        init_scopes_for_items(self, scope_path, &ast.items)?;
        resolve_imports(self, scope_path.package_id())?;
        // TODO: handle impls inside fns, etc.
        register_impls(self, scope_path, ast.items.iter())?;
        Ok(())
    }

    pub fn print_to_stdout(&mut self, data: impl AsRef<[u8]>) -> anyhow::Result<()> {
        if self.capture_stdout {
            self.stdout.extend_from_slice(data.as_ref());
        } else {
            stdout().write_all(data.as_ref())?;
            stdout().flush()?;
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum CrateSource {
    #[expect(dead_code)]
    SourceCode {
        file_name: String,
        content: String,
    },
    Bundled(&'static [u8]),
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

fn load_package_from_cache(file_path: &Path) -> anyhow::Result<Option<Package>> {
    if !file_path.fs_err_try_exists()? {
        return Ok(None);
    }
    // TODO: use mmap
    let content = fs_err::read(file_path)?;
    let package = postcard::from_bytes::<Package>(&content)?;
    info!("loaded package {} from cache", package.id().display());

    Ok(Some(package))
}

fn save_package_to_cache(package: &Package, file_path: &Path) -> anyhow::Result<()> {
    let mut writer = BufWriter::new(fs_err::File::create(file_path)?);
    postcard::to_io(package, &mut writer)?;
    writer.flush()?;
    writer.get_mut().sync_all()?;
    info!("saved package {} to cache", package.id().display());
    Ok(())
}

fn parse_source_code(name: &str, content: &str) -> anyhow::Result<syn::File> {
    let tokens = parse_tokens(name, content)?;
    syn::parse2(tokens).map_err(|e| {
        Error::single(
            ErrorId::SyntaxError,
            &e.span(),
            e.to_string(),
            "invalid syntax".into(),
        )
        .into()
    })
}
