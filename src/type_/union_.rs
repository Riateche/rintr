use {
    crate::{
        PackageId, ScopePath,
        definitions::{Knowns, ParameterValue, SubstitutionContext, UnionDefinition},
        error::{ErrorLevel, Result},
        packages::Definitions,
        type_::{Region, RegionSlots},
    },
    itertools::Itertools,
    serde::{Deserialize, Serialize},
    std::fmt,
};

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct UnionType {
    union_scope_path: ScopePath,
    params: Vec<ParameterValue>,
    /// The lifetime arguments. See [`RegionSlots`].
    regions: RegionSlots,
}

impl UnionType {
    pub fn new(union_scope_path: ScopePath, params: Vec<ParameterValue>) -> Self {
        Self {
            union_scope_path,
            params,
            regions: RegionSlots::default(),
        }
    }

    pub fn with_regions(mut self, regions: Vec<Region>) -> Self {
        self.regions = RegionSlots::new(regions);
        self
    }

    pub fn regions(&self) -> &[Region] {
        self.regions.regions()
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
        )
        .with_regions(self.regions().to_vec()))
    }

    pub fn union_definition(
        &self,
        context: Definitions<'_>,
        knowns: &Knowns,
        error_level: ErrorLevel,
    ) -> Result<UnionDefinition> {
        // Memoized under the same reasoning as `StructType::struct_definition`: with empty
        // knowns nothing before the cache can fail for a reason the key leaves out.
        if knowns.is_empty() {
            return context
                .global_caches
                .unions
                .get_or_compute(self, error_level, || {
                    self.resolve_definition(context, knowns, error_level)
                });
        }
        self.resolve_definition(context, knowns, error_level)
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
        if !self.params.is_empty() {
            write!(f, "<{}>", self.params.iter().format(", "))?;
        }
        Ok(())
    }
}
