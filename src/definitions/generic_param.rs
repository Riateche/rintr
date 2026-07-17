//! Generic type parameters.

use {
    crate::{ScopePath, type_::Type},
    serde::{Deserialize, Serialize},
    std::{
        hash::{Hash, Hasher},
        sync::Arc,
    },
    syn::Ident,
};

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
struct GenericParamInner {
    parent_scope_path: ScopePath,
    ident: Ident,
    #[serde(with = "serde_rc")]
    default: Option<Arc<syn::Type>>,
}

/// Type namespace item corresponding to a generic type parameter.
///
/// `GenericTypeParameter` represents any type parameter introduced in scope, such as
/// `fn x<T>()`, `enum<T> {}`, `impl<T>`, etc. Type parameters cannot be used in
/// imports.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GenericTypeParameter(#[serde(with = "serde_rc")] Arc<GenericParamInner>);

impl GenericTypeParameter {
    pub fn new(parent_scope_path: ScopePath, ident: Ident, default: Option<syn::Type>) -> Self {
        Self(Arc::new(GenericParamInner {
            parent_scope_path,
            ident,
            default: default.map(Arc::new),
        }))
    }

    pub fn ident(&self) -> &Ident {
        &self.0.ident
    }

    pub fn parent_scope_path(&self) -> &ScopePath {
        &self.0.parent_scope_path
    }

    pub fn default(&self) -> Option<&Arc<syn::Type>> {
        self.0.default.as_ref()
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

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GenericParams {
    pub params: Vec<GenericTypeParameter>,
    pub values: Vec<Type>,
}

impl GenericParams {
    pub fn new(params: Vec<GenericTypeParameter>) -> Self {
        Self {
            values: Vec::new(),
            params,
        }
    }

    /// Returns `true` if the generic params is [`Set`].
    ///
    /// [`Set`]: GenericParams::Set
    #[must_use]
    pub fn is_set(&self) -> bool {
        self.params.len() == self.values.len()
    }
}
