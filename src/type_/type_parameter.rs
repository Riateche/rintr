use {
    crate::{PackageId, ScopePath},
    serde::{Deserialize, Serialize},
    std::{
        hash::{Hash, Hasher},
        sync::Arc,
    },
    syn::Ident,
};

#[derive(derive_more::Debug, PartialEq, Eq, Serialize, Deserialize)]
struct TypeParameterInner {
    /// Scope in which the type parameter is declared. It can be any of:
    /// struct, enum, impl, fn, trait, type alias, associated type.
    declaration_scope_path: ScopePath,
    ident: Ident,
    /// Default value provided at declaration, e.g. `trait Add<Rhs = Self>`.
    #[serde(with = "serde_rc")]
    #[debug(skip)]
    default: Option<Arc<syn::Type>>,
    /// Whether the parameter is declared `#[may_dangle]`.
    may_dangle: bool,
}

/// Generic type parameter, typically declared in the angle brackets (e.g. `impl<T>`).
///
/// `TypeParameter` represents any type parameter introduced in scope, such as
/// `fn x<T>()`, `enum<T> {}`, `impl<T>`, etc. Type parameters cannot be used in
/// imports.
///
/// Each trait has an implicit `Self` type parameter (also represented by a `TypeParameter` value).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TypeParameter(#[serde(with = "serde_rc")] Arc<TypeParameterInner>);

impl TypeParameter {
    pub fn new(
        declaration_scope_path: ScopePath,
        ident: Ident,
        default: Option<syn::Type>,
        may_dangle: bool,
    ) -> Self {
        Self(Arc::new(TypeParameterInner {
            declaration_scope_path,
            ident,
            default: default.map(Arc::new),
            may_dangle,
        }))
    }

    /// Whether the parameter is declared `#[may_dangle]`: the `Drop` implementation it is
    /// declared in promises not to use a value of the type, beyond dropping it.
    pub fn may_dangle(&self) -> bool {
        self.0.may_dangle
    }

    pub fn ident(&self) -> &Ident {
        &self.0.ident
    }

    pub fn declaration_scope_path(&self) -> &ScopePath {
        &self.0.declaration_scope_path
    }

    pub fn default(&self) -> Option<&Arc<syn::Type>> {
        self.0.default.as_ref()
    }

    pub fn description_for_error(&self) -> String {
        format!("type parameter `{}`", self.ident())
    }

    pub fn owner_package(&self) -> &PackageId {
        self.declaration_scope_path().package_id()
    }
}

impl PartialEq for TypeParameter {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}
impl Eq for TypeParameter {}
impl Hash for TypeParameter {
    fn hash<H: Hasher>(&self, state: &mut H) {
        Arc::as_ptr(&self.0).hash(state);
    }
}
