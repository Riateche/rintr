use {
    crate::{
        PackageId, ScopePath,
        definitions::{
            DisplayValues, Knowns, ParameterValue, StructDefinition, SubstitutionContext,
        },
        error::{Context, ErrorLevel, Result},
        execution::MemoryRef,
        infer::{erase_regions_in_values, values_have_regions},
        layout::MemoryLayout,
        packages::Definitions,
        type_::{ClosureType, Region, RegionSlots},
    },
    serde::{Deserialize, Serialize},
    std::{borrow::Cow, fmt},
};

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct StructType {
    struct_scope_path: ScopePath,
    params: Vec<ParameterValue>,
    /// The lifetimes of the captures, if this is a closure. See [`RegionSlots`].
    capture_regions: RegionSlots,
}

impl StructType {
    pub fn new(struct_scope_path: ScopePath, params: Vec<ParameterValue>) -> Self {
        Self {
            struct_scope_path,
            params,
            capture_regions: RegionSlots::default(),
        }
    }

    pub fn with_capture_regions(mut self, regions: Vec<Region>) -> Self {
        self.capture_regions = RegionSlots::new(regions);
        self
    }

    pub fn capture_regions(&self) -> &[Region] {
        self.capture_regions.regions()
    }

    pub fn struct_scope_path(&self) -> &ScopePath {
        &self.struct_scope_path
    }

    pub fn params(&self) -> &[ParameterValue] {
        &self.params
    }

    pub fn type_scope_path(&self) -> ScopePath {
        self.struct_scope_path.clone()
    }

    pub fn owner_package(&self) -> &PackageId {
        self.struct_scope_path.package_id()
    }

    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        Ok(Self::new(
            self.struct_scope_path.clone(),
            self.params
                .iter()
                .map(|g| g.substitute_params(context))
                .collect::<Result<Vec<_>>>()?,
        )
        .with_capture_regions(self.capture_regions().to_vec()))
    }

    /// The same type with its lifetimes erased.
    ///
    /// Types are the same type whatever their lifetimes, so that is what a definition is
    /// kept for. One made with the lifetimes of whoever asks first would hand those to
    /// everyone who asks later.
    fn without_regions(&self) -> Cow<'_, Self> {
        if self.capture_regions().is_empty() && !values_have_regions(&self.params) {
            return Cow::Borrowed(self);
        }
        Cow::Owned(Self::new(
            self.struct_scope_path.clone(),
            erase_regions_in_values(&self.params),
        ))
    }

    /// The definition of the struct with the generic arguments of this type put in. The
    /// lifetimes among them are not: see [`Self::without_regions`].
    pub fn struct_definition(
        &self,
        context: Definitions<'_>,
        knowns: &Knowns,
        error_level: ErrorLevel,
    ) -> Result<StructDefinition> {
        let this = self.without_regions();
        let this = &*this;
        // With empty knowns nothing before the cache can fail for a reason the key leaves
        // out, so the whole resolution is memoized rather than just the substitution at the
        // end. That is the repeated case: every byte size and field offset comes through here
        // while code runs, and the name lookup and bounds check dominate what it costs.
        if knowns.is_empty() {
            return context
                .global_caches
                .structs
                .get_or_compute(this, error_level, || {
                    this.resolve_definition(context, knowns, error_level)
                });
        }
        this.resolve_definition(context, knowns, error_level)
    }

    pub fn is_closure(&self) -> bool {
        self.struct_scope_path
            .last()
            .is_some_and(|last| last.is_closure())
    }

    /// Resolve the item `self` names and apply `self`'s type arguments to it.
    fn resolve_definition(
        &self,
        context: Definitions<'_>,
        knowns: &Knowns,
        error_level: ErrorLevel,
    ) -> Result<StructDefinition> {
        let definition = if self.is_closure() {
            let resolved_closures = context
                .package_caches(self.struct_scope_path.package_id())?
                .resolved_closures
                .lock();
            resolved_closures
                .get(&ClosureType::new(self.struct_scope_path.clone()))
                .context(error_level, "unresolved closure")?
                .struct_definition
                .clone()
        } else {
            context
                .item_graph
                .struct_item(&self.struct_scope_path)?
                .definition(context, error_level)?
        };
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
            .structs
            .get_or_compute(self, error_level, || {
                definition.substitute_params(substitution_context)
            })
    }

    pub fn description_for_error(&self) -> String {
        if self.is_closure() {
            format!("closure struct `{}`", self.struct_scope_path)
        } else {
            format!("struct `{}`", self)
        }
    }

    pub fn display_value(
        &self,
        layout: &MemoryLayout,
        memory: &MemoryRef,
        context: Definitions<'_>,
    ) -> Result<String> {
        let fields_layout = layout
            .kind
            .as_struct_or_tuple()
            .context(ErrorLevel::Detailed, "struct memory layout kind mismatch")?;
        // Still resolved for the name only; the memo makes this a lookup, not a scope walk.
        let definition = self.struct_definition(context, &Knowns::EMPTY, ErrorLevel::Detailed)?;
        let fields = definition
            .fields()
            .display(&fields_layout.fields, memory, context)?;
        let ident = definition
            .ident()
            .context(ErrorLevel::Detailed, "expected regular struct")?;
        Ok(format!("{}{}", ident, fields))
    }
}

impl fmt::Display for StructType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.is_closure() {
            write!(f, "ClosureStruct({})", self.struct_scope_path)?;
        } else {
            write!(f, "{}", self.struct_scope_path)?;
        }
        write!(f, "{}", DisplayValues(&self.params))
    }
}
