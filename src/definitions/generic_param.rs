//! Generic type parameters.

use {
    crate::{
        PackageId, ScopePath, bail,
        definitions::{TraitInstance, bounds::Bounds},
        ensure,
        error::{Error, ErrorId, ErrorLevel, Result},
        scopes::Definitions,
        type_::Type,
    },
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
    /// struct, enum, impl, fn, trait, type alias, associated type.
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

/// Type parameters, their values and bounds on them.
///
/// When type substitution happens, values and bounds of all parameters
/// are adjusted accordingly. Parameters themselves never change.
///
/// Note that values often contain other type parameters. They're not guaranteed
/// to be concrete.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TypeParameters {
    params: Vec<TypeParameter>,
    /// params and values have the same length.
    values: Vec<Type>,
    bounds: Bounds,
}

impl TypeParameters {
    pub fn empty() -> Self {
        Self::new(Vec::new(), Bounds::empty())
    }

    /// Create a new set of parameters with unset values.
    pub fn new(params: Vec<TypeParameter>, bounds: Bounds) -> Self {
        Self {
            values: params.iter().cloned().map(Type::GenericParameter).collect(),
            params,
            bounds,
        }
    }

    /// Returns first parameter that has unset value or a value containing a type parameter.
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

    /// Returns an error if there are any parameters that are not set to concrete types.
    pub fn ensure_all_set(&self, span: &Span, error_level: ErrorLevel) -> Result<()> {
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
                    error_level,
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

    pub fn append_bounds(&mut self, other: &Bounds) {
        self.bounds.append(other);
    }

    pub fn substitute_params(
        &self,
        context: Definitions<'_>,
        span: &Span,
        mapping: &IndexMap<Type, Type>,
        known_impl: Option<&(Type, TraitInstance)>,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        let bounds =
            self.bounds
                .substitute_params(mapping, known_impl, context, span, error_level)?;
        let mut values = Vec::new();
        for (i, param) in self.params.iter().enumerate() {
            let value = if let Some(value) = mapping.get(&Type::GenericParameter(param.clone())) {
                value.clone()
            } else if let Some(old_value) = self.values.get(i) {
                old_value.substitute_params(context, span, mapping, error_level)?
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

    pub fn pairs(&self) -> impl Iterator<Item = (&TypeParameter, &Type)> {
        self.params.iter().zip(&self.values)
    }

    pub fn current_mapping(&self) -> impl Iterator<Item = (TypeParameter, Type)> {
        self.params
            .iter()
            .zip(&self.values)
            .filter(|(a, b)| Some(*a) != b.as_generic_parameter())
            .map(|(a, b)| (a.clone(), b.clone()))
    }

    pub fn create_mapping(&self, new_values: &[Type]) -> Result<IndexMap<Type, Type>> {
        ensure!(
            self.params.len() == new_values.len(),
            ErrorLevel::Detailed,
            "generic argument count mismatch"
        );
        Ok(self
            .params
            .iter()
            .cloned()
            .map(Type::GenericParameter)
            .zip(new_values.iter().cloned())
            .collect())
    }
}
