//! Generic type parameters.

use {
    crate::{
        Error, ErrorId, ScopePath, context::InterpreterContext, definitions::bounds::Bounds,
        type_::Type,
    },
    anyhow::bail,
    indexmap::IndexMap,
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
    std::{
        hash::{Hash, Hasher},
        sync::Arc,
    },
    syn::Ident,
};

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
struct TypeParameterInner {
    /// Scope in which the type parameter is declared. It can be any of:
    /// struct, enum, impl, fn, trait.
    declaration_scope_path: ScopePath,
    ident: Ident,
    /// Default value provided at declaration, e.g. `trait Add<Rhs = Self>`.
    #[serde(with = "serde_rc")]
    default: Option<Arc<syn::Type>>,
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
    ) -> Self {
        Self(Arc::new(TypeParameterInner {
            declaration_scope_path,
            ident,
            default: default.map(Arc::new),
        }))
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

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TypeParameterDeclaration {
    type_parameters: Vec<TypeParameter>,
    bounds: Bounds,
}

impl TypeParameterDeclaration {
    pub fn new(type_parameters: Vec<TypeParameter>, bounds: Bounds) -> Self {
        Self {
            type_parameters,
            bounds,
        }
    }

    pub fn type_parameters(&self) -> &[TypeParameter] {
        &self.type_parameters
    }

    pub fn type_parameters_as_types(&self) -> impl Iterator<Item = Type> + '_ {
        self.type_parameters
            .iter()
            .map(|t| Type::GenericParameter(t.clone()))
    }

    #[expect(dead_code)]
    pub fn bounds(&self) -> &Bounds {
        &self.bounds
    }

    pub fn is_empty(&self) -> bool {
        self.type_parameters.is_empty()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GenericParams {
    params: Vec<TypeParameter>,
    values: Vec<Type>,
    bounds: Bounds,
}

impl GenericParams {
    pub fn new(params: Vec<TypeParameter>, bounds: Bounds) -> Self {
        Self {
            values: Vec::new(),
            params,
            bounds,
        }
    }

    /// Returns `true` if the generic params is [`Set`].
    ///
    /// [`Set`]: GenericParams::Set
    #[must_use]
    pub fn is_set(&self) -> bool {
        self.params.len() == self.values.len() && self.values.iter().all(|v| !v.has_type_params())
    }

    pub fn first_unset_param(&self) -> Option<&TypeParameter> {
        if self.params.len() != self.values.len() {
            return self.params.first();
        }
        self.params
            .iter()
            .zip(&self.values)
            .find(|(_, v)| v.has_type_params())
            .map(|(p, _)| p)
    }

    pub fn ensure_all_set(&self, span: &Span) -> anyhow::Result<()> {
        if let Some(unset_param) = self.first_unset_param() {
            bail!(
                Error::new(
                    ErrorId::CannotInferType,
                    span,
                    "type annotation needed",
                    format!(
                        "cannot infer type of the type parameter `{}`",
                        unset_param.ident(),
                    ),
                )
                .with_detail(unset_param.ident(), "type parameter defined here")
            );
        }
        Ok(())
    }

    pub fn params(&self) -> &[TypeParameter] {
        &self.params
    }

    pub fn values(&self) -> &[Type] {
        &self.values
    }

    pub fn bounds(&self) -> &Bounds {
        &self.bounds
    }

    pub fn substitute_params(
        &self,
        mapping: &IndexMap<TypeParameter, Type>,
        context: &InterpreterContext,
        call_site: &Span,
    ) -> anyhow::Result<Self> {
        let bounds = self.bounds.substitute_params(mapping, context, call_site)?;
        let mut values = Vec::new();
        for (i, param) in self.params.iter().enumerate() {
            let value = if let Some(value) = mapping.get(param) {
                value.clone()
            } else if let Some(old_value) = self.values.get(i) {
                old_value.substitute_params(mapping)
            } else {
                Type::GenericParameter(param.clone())
            };
            values.push(value);
        }
        Ok(Self {
            params: self.params.clone(),
            values,
            bounds,
        })
    }
}

impl From<TypeParameterDeclaration> for GenericParams {
    fn from(value: TypeParameterDeclaration) -> Self {
        Self::new(value.type_parameters, value.bounds)
    }
}
