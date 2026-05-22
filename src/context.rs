use {
    crate::{builtins::builtin_methods, method::Method, type_::Type},
    std::collections::HashMap,
};

use syn::Ident;

use crate::builtins::{TypeStorage, builtin_types};
use crate::source::SourceStorage;
use crate::value::Value;

pub struct EnumDef {
    pub variants: Vec<String>,
}

pub struct InterpreterContext {
    pub source_storage: SourceStorage,
    pub type_defs: HashMap<String, EnumDef>,
    pub methods: HashMap<(Type, String), Method>,
    pub types: TypeStorage,

    pub capture_stdout: bool,
    pub run_tests: bool,
    pub stdout: Vec<u8>,
}

impl InterpreterContext {
    pub fn new() -> Self {
        InterpreterContext {
            source_storage: SourceStorage::new(),
            type_defs: HashMap::new(),
            methods: builtin_methods()
                .into_iter()
                .map(|method| {
                    (
                        (method.receiver_type.clone(), method.name.to_string()),
                        method,
                    )
                })
                .collect(),
            types: builtin_types(),
            capture_stdout: false,
            run_tests: false,
            stdout: Vec::new(),
        }
    }
}

pub struct FunctionContext<'a> {
    pub interpreter: &'a mut InterpreterContext,
    // TODO: existing items, imports, etc.
    pub arguments: Vec<Binding>,
    pub scopes: Vec<ScopeContext>,
}

pub struct ScopeContext {
    pub bindings: Vec<Binding>,
}

pub struct Binding {
    pub ident: Ident,
    pub value: Box<dyn Value>,
}
