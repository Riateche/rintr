use {
    crate::{
        PackageId, ScopePath,
        definitions::{DisplayValues, EnumDefinition, Knowns, ParameterValue, SubstitutionContext},
        error::{ErrorLevel, Result},
        execution::MemoryRef,
        infer::{erase_regions_in_values, values_have_regions},
        layout::MemoryLayout,
        packages::Definitions,
    },
    serde::{Deserialize, Serialize},
    std::{borrow::Cow, fmt},
};

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct EnumType {
    enum_scope_path: ScopePath,
    params: Vec<ParameterValue>,
}

impl EnumType {
    pub fn new(enum_scope_path: ScopePath, params: Vec<ParameterValue>) -> Self {
        Self {
            enum_scope_path,
            params,
        }
    }

    pub fn enum_scope_path(&self) -> &ScopePath {
        &self.enum_scope_path
    }

    pub fn params(&self) -> &[ParameterValue] {
        &self.params
    }

    pub fn type_scope_path(&self) -> ScopePath {
        self.enum_scope_path.clone()
    }

    pub fn owner_package(&self) -> &PackageId {
        self.enum_scope_path.package_id()
    }

    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        Ok(Self::new(
            self.enum_scope_path.clone(),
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
            self.enum_scope_path.clone(),
            erase_regions_in_values(&self.params),
        ))
    }

    /// The definition of the enum with the generic arguments of this type put in, except
    /// for the lifetimes among them.
    pub fn enum_definition(
        &self,
        context: Definitions<'_>,
        knowns: &Knowns,
        error_level: ErrorLevel,
    ) -> Result<EnumDefinition> {
        let this = self.without_regions();
        let this = &*this;
        // With empty knowns nothing before the cache can fail for a reason the key leaves
        // out, so the whole resolution is memoized rather than just the substitution at the
        // end. That is the repeated case: every byte size and field offset comes through here
        // while code runs, and the name lookup and bounds check dominate what it costs.
        if knowns.is_empty() {
            return context
                .global_caches
                .enums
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
    ) -> Result<EnumDefinition> {
        let definition = context
            .item_graph
            .enum_item(&self.enum_scope_path)?
            .definition(context, error_level)?;
        let mapping = definition.params().create_mapping(&self.params)?;
        let substitution_context = SubstitutionContext::new(context, &mapping, knowns, error_level);
        // Verified before the cache is consulted, so a failure caused by the caller's knowns is
        // never stored under a key that does not mention them.
        definition
            .params()
            .bounds()
            .substitute_params(substitution_context)?;
        // `knowns` is deliberately not in the key. A struct or enum inherits no knowns from
        // its enclosing items -- its bounds are parsed under `Knowns::EMPTY` -- and a
        // `Type::Parameter` is identified by its declaration site, so two callers holding an
        // equal `self` are looking at the same parameters declared in the same scope. What
        // differs between their knowns is the bounds of *their* enclosing items, which cannot
        // reach this substitution.
        context
            .global_caches
            .enums
            .get_or_compute(self, error_level, || {
                definition.substitute_params(substitution_context)
            })
    }

    pub fn description_for_error(&self) -> String {
        format!("enum `{}`", self)
    }

    pub fn display_value(
        &self,
        layout: &MemoryLayout,
        memory: &MemoryRef,
        context: Definitions<'_>,
    ) -> Result<String> {
        // Only supported for concrete types, so no `Knowns` should be needed.
        self.enum_definition(context, &Knowns::EMPTY, ErrorLevel::Detailed)?
            .display(layout, memory, context)
    }
}

impl fmt::Display for EnumType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.enum_scope_path)?;
        write!(f, "{}", DisplayValues(&self.params))
    }
}
