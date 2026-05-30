use {
    crate::{
        binding::BindingFrames,
        builtins::builtin_methods,
        package::Package,
        scope::{PackageId, ScopePath, Scopes},
    },
    std::collections::HashMap,
};

use crate::builtins::{TypeStorage, builtin_types};
use crate::source::SourceStorage;

pub struct InterpreterContext {
    pub source_storage: SourceStorage,
    pub scopes: Scopes,
    pub packages: HashMap<PackageId, Package>,
    pub binding_frames: BindingFrames,
    pub types: TypeStorage,
    #[expect(dead_code, reason = "may be useful later")]
    pub package_id: PackageId,
    pub default_scope_path: ScopePath,

    pub capture_stdout: bool,
    pub run_tests: bool,
    pub overflow_checks: bool,
    pub stdout: Vec<u8>,
}

impl InterpreterContext {
    pub fn new() -> Self {
        let package_id = PackageId::new("rintr:///".into());
        let default_scope_path = ScopePath::new_package_root(package_id.clone());

        let mut package = Package::new(package_id.clone());
        package.methods.extend(
            builtin_methods()
                .into_iter()
                .flat_map(|m| Some(((m.receiver_type.clone()?, m.name.to_string()), m))),
        );
        InterpreterContext {
            source_storage: SourceStorage::new(),
            binding_frames: BindingFrames::new(),
            scopes: Scopes::new(package_id.clone()),
            package_id: package_id.clone(),
            packages: [(package_id, package)].into_iter().collect(),
            default_scope_path,
            types: builtin_types(),
            capture_stdout: false,
            overflow_checks: true,
            run_tests: false,
            stdout: Vec::new(),
        }
    }
}
