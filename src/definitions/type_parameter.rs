//! Generic type parameters.

use {
    crate::{
        bail,
        definitions::{TraitInstance, bounds::Bounds},
        ensure,
        error::{Error, ErrorId, ErrorLevel, Result},
        packages::Definitions,
        type_::{Type, TypeParameter},
    },
    indexmap::IndexMap,
    serde::{Deserialize, Serialize},
};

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
            values: params.iter().cloned().map(Type::Parameter).collect(),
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
    pub fn ensure_all_set(&self, error_level: ErrorLevel) -> Result<()> {
        if let Some(unset_param) = self.first_unset_param() {
            bail!(
                Error::new_spanless_with_secondary(
                    ErrorId::CannotInferType,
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
        mapping: &IndexMap<Type, Type>,
        known_impl: Option<&(Type, TraitInstance)>,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        let bounds = self
            .bounds
            .substitute_params(context, mapping, known_impl, error_level)?;
        let mut values = Vec::new();
        for (i, param) in self.params.iter().enumerate() {
            let value = if let Some(value) = mapping.get(&Type::Parameter(param.clone())) {
                value.clone()
            } else if let Some(old_value) = self.values.get(i) {
                old_value.substitute_params(context, mapping, error_level)?
            } else {
                Type::Parameter(param.clone())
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
            .map(Type::Parameter)
            .zip(new_values.iter().cloned())
            .collect())
    }
}
