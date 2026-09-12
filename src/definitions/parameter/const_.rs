use {
    crate::{
        PackageId, ScopePath,
        definitions::{ParamMapping, Parameter},
        type_::IntegerValue,
    },
    derive_more::From,
    serde::{Deserialize, Serialize},
    std::{
        fmt::{self, Display, Formatter},
        hash::{Hash, Hasher},
        sync::Arc,
    },
    syn::Ident,
};

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
struct ConstParameterInner {
    /// Scope in which the type parameter is declared. It can be any of:
    /// struct, enum, impl, fn, trait, type alias, associated type.
    declaration_scope_path: ScopePath,
    ident: Ident,
    type_: syn::Type,
    /// Default value provided at declaration, e.g. `trait Add<Rhs = Self>`.
    #[serde(with = "serde_rc")]
    default: Option<Arc<syn::Expr>>,
}

/// Generic type parameter, typically declared in the angle brackets (e.g. `impl<T>`).
///
/// `TypeParameter` represents any type parameter introduced in scope, such as
/// `fn x<T>()`, `enum<T> {}`, `impl<T>`, etc. Type parameters cannot be used in
/// imports.
///
/// Each trait has an implicit `Self` type parameter (also represented by a `TypeParameter` value).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConstParameter(#[serde(with = "serde_rc")] Arc<ConstParameterInner>);

impl ConstParameter {
    pub fn new(
        declaration_scope_path: ScopePath,
        ident: Ident,
        type_: syn::Type,
        default: Option<syn::Expr>,
    ) -> Self {
        Self(Arc::new(ConstParameterInner {
            declaration_scope_path,
            ident,
            type_,
            default: default.map(Arc::new),
        }))
    }

    pub fn ident(&self) -> &Ident {
        &self.0.ident
    }

    #[allow(dead_code)]
    pub fn type_(&self) -> &syn::Type {
        &self.0.type_
    }

    pub fn declaration_scope_path(&self) -> &ScopePath {
        &self.0.declaration_scope_path
    }

    pub fn default(&self) -> Option<&Arc<syn::Expr>> {
        self.0.default.as_ref()
    }

    #[allow(dead_code)]
    pub fn description_for_error(&self) -> String {
        format!("const parameter `{}`", self.ident())
    }

    #[allow(dead_code)]
    pub fn owner_package(&self) -> &PackageId {
        self.declaration_scope_path().package_id()
    }
}

impl PartialEq for ConstParameter {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}
impl Eq for ConstParameter {}
impl Hash for ConstParameter {
    fn hash<H: Hasher>(&self, state: &mut H) {
        Arc::as_ptr(&self.0).hash(state);
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, From, Serialize, Deserialize)]
pub enum ConstParameterValue {
    Integer(IntegerValue),
    Param(ConstParameter),
    Infer,
}

impl Display for ConstParameterValue {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        match self {
            ConstParameterValue::Integer(value) => write!(f, "{value}"),
            ConstParameterValue::Param(value) => write!(f, "{}", value.ident()),
            ConstParameterValue::Infer => write!(f, "_"),
        }
    }
}

impl ConstParameterValue {
    /// Returns `true` if the const parameter value is [`Integer`].
    ///
    /// [`Integer`]: ConstParameterValue::Integer
    #[must_use]
    pub fn is_integer(&self) -> bool {
        matches!(self, Self::Integer(..))
    }

    /// Returns `true` if the const parameter value is [`Param`].
    ///
    /// [`Param`]: ConstParameterValue::Param
    #[must_use]
    pub fn is_param(&self) -> bool {
        matches!(self, Self::Param(..))
    }

    pub fn has_unknowns(&self, known_params: &[Parameter]) -> bool {
        match self {
            ConstParameterValue::Integer(_) => false,
            ConstParameterValue::Param(param) => {
                !known_params.contains(&Parameter::Const(param.clone()))
            }
            ConstParameterValue::Infer => true,
        }
    }

    pub fn substitute_params(&self, mapping: &ParamMapping) -> Self {
        match self {
            ConstParameterValue::Integer(value) => ConstParameterValue::Integer(value.clone()),
            ConstParameterValue::Param(value) => {
                if let Some(mapped) = mapping.consts.get(value) {
                    mapped.clone()
                } else {
                    ConstParameterValue::Param(value.clone())
                }
            }
            ConstParameterValue::Infer => ConstParameterValue::Infer,
        }
    }

    /// Returns `true` if the const parameter value is [`Infer`].
    ///
    /// [`Infer`]: ConstParameterValue::Infer
    #[must_use]
    pub fn is_infer(&self) -> bool {
        matches!(self, Self::Infer)
    }
}
