use {
    crate::{
        PackageId, ScopePath,
        definitions::{
            DisplayValues, Knowns, ParameterValue, SubstitutionContext, UnionDefinition,
        },
        error::{ErrorLevel, Result},
        infer::{erase_regions_in_values, values_have_regions},
        packages::Definitions,
    },
    serde::{Deserialize, Serialize},
    std::{borrow::Cow, fmt},
};

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct UnionType {
    union_scope_path: ScopePath,
    params: Vec<ParameterValue>,
}

impl UnionType {
    pub fn new(union_scope_path: ScopePath, params: Vec<ParameterValue>) -> Self {
        Self {
            union_scope_path,
            params,
        }
    }

    pub fn union_scope_path(&self) -> &ScopePath {
        &self.union_scope_path
    }

    pub fn params(&self) -> &[ParameterValue] {
        &self.params
    }

    pub fn type_scope_path(&self) -> ScopePath {
        self.union_scope_path.clone()
    }

    pub fn owner_package(&self) -> &PackageId {
        self.union_scope_path.package_id()
    }

    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        Ok(Self::new(
            self.union_scope_path.clone(),
            self.params
                .iter()
                .map(|g| g.substitute_params(context))
                .collect::<Result<Vec<_>>>()?,
        ))
    }

    /// The same type with its lifetimes erased: see `StructType::without_regions`.
    fn without_regions(&self) -> Cow<'_, Self> {
        if !values_have_regions(&self.params) {
            return Cow::Borrowed(self);
        }
        Cow::Owned(Self::new(
            self.union_scope_path.clone(),
            erase_regions_in_values(&self.params),
        ))
    }

    /// The definition of the union with the generic arguments of this type put in, except
    /// for the lifetimes among them.
    pub fn union_definition(
        &self,
        context: Definitions<'_>,
        knowns: &Knowns,
        error_level: ErrorLevel,
    ) -> Result<UnionDefinition> {
        let this = self.without_regions();
        let this = &*this;
        // Memoized under the same reasoning as `StructType::struct_definition`: with empty
        // knowns nothing before the cache can fail for a reason the key leaves out.
        if knowns.is_empty() {
            return context
                .global_caches
                .unions
                .get_or_compute(this, error_level, || {
                    this.resolve_definition(context, knowns, error_level)
                });
        }
        this.resolve_definition(context, knowns, error_level)
    }

    /// Resolve the item `self` names and apply `self`'s type arguments to it.
    fn resolve_definition(
        &self,
        context: Definitions<'_>,
        knowns: &Knowns,
        error_level: ErrorLevel,
    ) -> Result<UnionDefinition> {
        let definition = context
            .item_graph
            .union_item(&self.union_scope_path)?
            .definition(context, error_level)?;
        let mapping = definition.params().create_mapping(&self.params)?;
        let substitution_context = SubstitutionContext::new(context, &mapping, knowns, error_level);
        // Verified before the cache is consulted, so a failure caused by the caller's knowns is
        // never stored under a key that does not mention them.
        definition
            .params()
            .bounds()
            .substitute_params(substitution_context)?;
        // `knowns` is deliberately not in the key, for the reason spelled out in
        // `StructType::resolve_definition`.
        context
            .global_caches
            .unions
            .get_or_compute(self, error_level, || {
                definition.substitute_params(substitution_context)
            })
    }

    pub fn description_for_error(&self) -> String {
        format!("union `{}`", self)
    }

    /// Rust gives a union no `Display` or `Debug`, so there is no field this is expected to
    /// show. Naming one would claim it is the live one, and reading every field would both
    /// claim they all are and fail on the bytes a narrower field never wrote.
    pub fn display_value(&self, context: Definitions<'_>) -> Result<String> {
        let definition = self.union_definition(context, &Knowns::EMPTY, ErrorLevel::Detailed)?;
        Ok(format!("{} {{ .. }}", definition.ident()))
    }
}

impl fmt::Display for UnionType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.union_scope_path)?;
        write!(f, "{}", DisplayValues(&self.params))
    }
}
