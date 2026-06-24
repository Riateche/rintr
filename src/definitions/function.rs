use {std::sync::Arc, syn::Ident};

use proc_macro2::Span;

use crate::{scope_path::ScopePath, type_::FnType, value::ValueBox};

#[derive(Debug)]
struct FunctionDefinitionInner {
    ident: Ident,
    is_test: bool,
    implementation: FunctionImplementation,
    fn_type: FnType,
    /// Definition scope. Used as a parent scope for the block when executing the function.
    scope_path: ScopePath,
}

impl FunctionDefinitionInner {}

#[derive(Debug, Clone)]
pub struct FunctionDefinition(Arc<FunctionDefinitionInner>);

impl PartialEq for FunctionDefinition {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}
impl Eq for FunctionDefinition {}
impl std::hash::Hash for FunctionDefinition {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        Arc::as_ptr(&self.0).hash(state);
    }
}

impl FunctionDefinition {
    pub fn new(
        ident: Ident,
        is_test: bool,
        implementation: FunctionImplementation,
        fn_type: FnType,
        scope_path: ScopePath,
    ) -> Self {
        Self(Arc::new(FunctionDefinitionInner {
            ident,
            is_test,
            implementation,
            fn_type,
            scope_path,
        }))
    }

    pub fn ident(&self) -> &Ident {
        &self.0.ident
    }

    pub fn is_test(&self) -> bool {
        self.0.is_test
    }

    pub fn implementation(&self) -> &FunctionImplementation {
        &self.0.implementation
    }

    pub fn fn_type(&self) -> &FnType {
        &self.0.fn_type
    }

    pub fn scope_path(&self) -> &ScopePath {
        &self.0.scope_path
    }
}

#[derive(Debug, Clone)]
pub enum FunctionImplementation {
    Normal(Box<syn::ItemFn>),
    Constructor(Constructor),
}

#[derive(Clone)]
pub struct Constructor {
    pub ident: Ident,
    pub function: ConstructorFn,
}

impl std::fmt::Debug for Constructor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Constructor")
            .field("ident", &self.ident)
            .finish()
    }
}

type ConstructorFn = Arc<dyn Fn(Vec<(Span, ValueBox)>) -> ValueBox + Send + Sync>;
