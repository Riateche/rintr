//! Generic type parameters.

use {
    crate::ScopePath,
    serde::{Deserialize, Serialize},
    std::{
        hash::{Hash, Hasher},
        sync::Arc,
    },
    syn::Ident,
};

#[derive(Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
struct GenericParamInner {
    parent_scope_path: ScopePath,
    ident: Ident,
}

/// Type namespace item corresponding to a generic type parameter.
///
/// `GenericTypeParameter` represents any type parameter introduced in scope, such as
/// `fn x<T>()`, `enum<T> {}`, `impl<T>`, etc. Type parameters cannot be used in
/// imports.
#[derive(Debug, Clone, PartialOrd, Ord, Serialize, Deserialize)]
pub struct GenericTypeParameter(#[serde(with = "serde_rc")] Arc<GenericParamInner>);

impl GenericTypeParameter {
    pub fn new(parent_scope_path: ScopePath, ident: Ident) -> Self {
        Self(Arc::new(GenericParamInner {
            parent_scope_path,
            ident,
        }))
    }

    pub fn ident(&self) -> &Ident {
        &self.0.ident
    }

    pub fn parent_scope_path(&self) -> &ScopePath {
        &self.0.parent_scope_path
    }
}

impl PartialEq for GenericTypeParameter {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}
impl Eq for GenericTypeParameter {}
impl Hash for GenericTypeParameter {
    fn hash<H: Hasher>(&self, state: &mut H) {
        Arc::as_ptr(&self.0).hash(state);
    }
}
