use {
    crate::{
        PackageId, ScopePath,
        definitions::{EnumDefinition, Knowns, ParameterValue, SubstitutionContext},
        error::{ErrorLevel, Result},
        execution::MemoryRef,
        packages::Definitions,
    },
    itertools::Itertools,
    serde::{Deserialize, Serialize},
    std::fmt,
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

    pub fn enum_definition(
        &self,
        context: Definitions<'_>,
        knowns: &Knowns,
        error_level: ErrorLevel,
    ) -> Result<EnumDefinition> {
        let key = (self.clone(), knowns.clone(), error_level);
        context.instantiations.enums.get_or_compute(&key, || {
            let definition = context
                .scopes
                .enum_item(&self.enum_scope_path)?
                .definition(context, error_level)?;
            let mapping = definition.params().create_mapping(&self.params)?;
            definition.substitute_params(SubstitutionContext::new(
                context,
                &mapping,
                knowns,
                error_level,
            ))
        })
    }

    pub fn try_byte_size(&self, context: Definitions<'_>) -> Result<Option<usize>> {
        // Only supported for concrete types, so no `Knowns` should be needed.
        self.enum_definition(context, &Knowns::EMPTY, ErrorLevel::Detailed)?
            .byte_size(context)
    }

    pub fn description_for_error(&self) -> String {
        format!("enum `{}`", self)
    }

    pub fn display_value(&self, memory: &MemoryRef, context: Definitions<'_>) -> Result<String> {
        // Only supported for concrete types, so no `Knowns` should be needed.
        self.enum_definition(context, &Knowns::EMPTY, ErrorLevel::Detailed)?
            .display(memory, context)
    }
}

impl fmt::Display for EnumType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.enum_scope_path)?;
        if !self.params.is_empty() {
            write!(f, "<{}>", self.params.iter().format(", "))?;
        }
        Ok(())
    }
}
