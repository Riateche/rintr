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
    params: Vec<GenericTypeParameter>,
    values: Vec<Type>,
    bounds: Bounds,
}

impl GenericParams {
    pub fn empty() -> Self {
        Self {
            params: Vec::new(),
            values: Vec::new(),
            bounds: Bounds::empty(),
        }
    }

    pub fn new(params: Vec<GenericTypeParameter>, bounds: Bounds) -> Self {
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

    pub fn first_unset_param(&self) -> Option<&GenericTypeParameter> {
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
                .with_detail(unset_param.ident(), "type parameter defined here".into())
            );
        }
        Ok(())
    }

    pub fn params(&self) -> &[GenericTypeParameter] {
        &self.params
    }

    pub fn values(&self) -> &[Type] {
        &self.values
    }

    #[allow(dead_code)]
    pub fn bounds(&self) -> &Bounds {
        &self.bounds
    }

    pub fn substitute_params(
        &self,
        mapping: &IndexMap<GenericTypeParameter, Type>,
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
