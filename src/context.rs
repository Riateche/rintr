use {
    crate::{
        CORE_PACKAGE_ID, Error, ErrorId, InterpreterConfig,
        binding::BindingFrames,
        builtins::{builtin_methods, builtin_trait_impls, register_language_prelude},
        bundled,
        executor::{init_scopes_for_items, register_impls},
        import::resolve_imports,
        method::MethodItem,
        operators::WellKnownTraits,
        package_id::{DEFAULT_PACKAGE_ID, PackageId},
        scope_path::ScopePath,
        scopes::Scopes,
        source::Source,
        span::parse_tokens,
    },
    std::{
        env,
        io::{Write, stdout},
        path::PathBuf,
    },
};

use crate::source::SourceStorage;

pub struct InterpreterContext {
    pub well_known_traits: WellKnownTraits,
    pub source_storage: SourceStorage,
    pub scopes: Scopes,
    pub binding_frames: BindingFrames,
    #[expect(dead_code, reason = "may be useful later")]
    pub package_id: PackageId,
    pub default_scope_path: ScopePath,

    pub capture_stdout: bool,
    pub run_tests: bool,
    #[expect(dead_code)]
    pub overflow_checks: bool,
    pub cache_dir: Option<PathBuf>,

    pub stdout: Vec<u8>,
}

impl InterpreterContext {
    pub fn new(config: InterpreterConfig) -> Self {
        let package_id = DEFAULT_PACKAGE_ID.clone();
        let default_scope_path = ScopePath::new_package_root(package_id.clone());
        let mut scopes = Scopes::new(package_id.clone());

        for method in builtin_methods() {
            scopes
                .add_method(&package_id, MethodItem::new_builtin(method))
                .expect("invalid built-in method");
        }
        for trait_impl in builtin_trait_impls(config.overflow_checks) {
            scopes
                .add_trait_impl(&package_id, trait_impl)
                .expect("invalid built-in trait impl");
        }
        let mut context = InterpreterContext {
            well_known_traits: WellKnownTraits::new(),
            source_storage: SourceStorage::new(),
            binding_frames: BindingFrames::new(),
            scopes,
            package_id: package_id.clone(),
            default_scope_path,
            capture_stdout: config.capture_stdout,
            overflow_checks: config.overflow_checks,
            run_tests: config.run_tests,
            cache_dir: config.cache_dir.clone(),
            stdout: Vec::new(),
        };

        register_language_prelude(&mut context).expect("failed to initialize context");

        // TODO: actually make it work
        if config.load_core {
            context
                .scopes
                .load_cache(&CORE_PACKAGE_ID, &config.cache_dir.clone().unwrap())
                .unwrap();
            // let mut source_map = postcard::from_bytes(crate::bundled::SOURCE_MAP)
            //     .expect("invalid bundled source map data");
            // proc_macro2::fallback::SourceMap::swap(&mut source_map);
            // context
            //     .load_bundled_crate(&CORE_PACKAGE_ID, bundled::CORE)
            //     .expect("failed to load core");
            // proc_macro2::fallback::SourceMap::swap(&mut source_map);
            context
                .scopes
                .add_dependency(&package_id, &CORE_PACKAGE_ID, "core")
                .expect("failed to add core dependency");
        }

        context
    }

    fn load_bundled_crate(&mut self, package_id: &PackageId, content: &[u8]) -> anyhow::Result<()> {
        tracing::trace!("OUT_DIR={:?}", env!("OUT_DIR"));
        self.scopes.add_crate(package_id.clone())?;
        // let source = self.source_storage.add(
        //     crate::source::SourceKind::NamedFragment(format!("{}.rs", package_id.display())),
        //     content.into(),
        // )?;
        let ast = postcard::from_bytes::<syn::File>(content)?;
        self.load_parsed_file(&ScopePath::new_package_root(package_id.clone()), &ast)
    }

    pub fn load_str_from_source(
        &mut self,
        scope_path: &ScopePath,
        source: &Source,
    ) -> anyhow::Result<()> {
        let tokens = parse_tokens(source)?;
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

const fn assert_send<T: Send>() {}
const _: () = assert_send::<InterpreterContext>();
