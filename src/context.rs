use crate::{
    binding::BindingFrames,
    builtins::builtin_methods,
    scope::{PackageId, ScopePath, Scopes},
};

use crate::builtins::{TypeStorage, builtin_types};
use crate::source::SourceStorage;

#[derive(Debug, Clone)]
pub struct EnumDef {
    pub ident: String,
    pub variants: Vec<String>,
}

pub struct InterpreterContext {
    pub source_storage: SourceStorage,
    pub scopes: Scopes,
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

        let mut scopes = Scopes::new(package_id.clone());
        scopes
            .get_mut(&default_scope_path)
            .expect("missing default scope")
            .methods
            .extend(
                builtin_methods()
                    .into_iter()
                    .map(|m| ((m.receiver_type.clone(), m.name.to_string()), m)),
            );
        InterpreterContext {
            source_storage: SourceStorage::new(),
            binding_frames: BindingFrames::new(),
            scopes,
            package_id,
            default_scope_path,
            types: builtin_types(),
            capture_stdout: false,
            overflow_checks: true,
            run_tests: false,
            stdout: Vec::new(),
        }
    }
}
