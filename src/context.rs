use {
    crate::{
        InterpreterConfig,
        binding::BindingFrames,
        builtins::{builtin_methods, builtin_trait_impls},
        operators::WellKnownTraits,
        package::Package,
        scope::{DEFAULT_PACKAGE_ID, PackageId, ScopePath, Scopes},
    },
    std::{
        collections::HashMap,
        io::{Write, stdout},
    },
};

use crate::source::SourceStorage;

pub struct InterpreterContext {
    pub well_known_traits: WellKnownTraits,
    pub source_storage: SourceStorage,
    pub scopes: Scopes,
    pub packages: HashMap<PackageId, Package>,
    pub binding_frames: BindingFrames,
    #[expect(dead_code, reason = "may be useful later")]
    pub package_id: PackageId,
    pub default_scope_path: ScopePath,

    pub capture_stdout: bool,
    pub run_tests: bool,
    #[expect(dead_code)]
    pub overflow_checks: bool,
    pub stdout: Vec<u8>,
}

impl InterpreterContext {
    pub fn new(config: InterpreterConfig) -> Self {
        let package_id = DEFAULT_PACKAGE_ID.clone();
        let default_scope_path = ScopePath::new_package_root(package_id.clone());

        let mut package = Package::new(package_id.clone());
        package.methods.extend(
            builtin_methods()
                .into_iter()
                .flat_map(|m| Some(((m.receiver_type().cloned()?, m.name.to_string()), m))),
        );
        for trait_impl in builtin_trait_impls(config.overflow_checks) {
            package
                .trait_impls
                .entry(trait_impl.type_.clone())
                .or_default()
                .push(trait_impl)
        }
        InterpreterContext {
            well_known_traits: WellKnownTraits::new(),
            source_storage: SourceStorage::new(),
            binding_frames: BindingFrames::new(),
            scopes: Scopes::new(package_id.clone()),
            package_id: package_id.clone(),
            packages: [(package_id, package)].into_iter().collect(),
            default_scope_path,
            capture_stdout: config.capture_stdout,
            overflow_checks: config.overflow_checks,
            run_tests: config.run_tests,
            stdout: Vec::new(),
        }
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

//const fn assert_send<T: Send>() {}
//const _: () = assert_send::<InterpreterContext>();
