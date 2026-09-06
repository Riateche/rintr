use {
    crate::{
        PackageId, ScopePath,
        definitions::EnumDefinition,
        error::{ErrorLevel, Result},
        execution::MemoryRef,
        packages::Definitions,
        type_::Type,
    },
    indexmap::IndexMap,
    itertools::Itertools,
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
    std::fmt,
};

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct EnumType {
    enum_scope_path: ScopePath,
    generics: Vec<Type>,
}

impl EnumType {
    pub fn new(enum_scope_path: ScopePath, generics: Vec<Type>) -> Self {
        Self {
            enum_scope_path,
            generics,
        }
    }

    pub fn enum_scope_path(&self) -> &ScopePath {
        &self.enum_scope_path
    }

    pub fn generics(&self) -> &[Type] {
        &self.generics
    }

    pub fn type_scope_path(&self) -> ScopePath {
        self.enum_scope_path.clone()
    }

    pub fn owner_package(&self) -> &PackageId {
        self.enum_scope_path.package_id()
    }

    pub fn substitute_params(
        &self,
        context: Definitions<'_>,
        span: &Span,
        mapping: &IndexMap<Type, Type>,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        Ok(Self::new(
            self.enum_scope_path.clone(),
            self.generics
                .iter()
                .map(|g| g.substitute_params(context, span, mapping, error_level))
                .collect::<Result<Vec<_>>>()?,
        ))
    }

    pub fn enum_definition(
        &self,
        context: Definitions<'_>,
        span: &Span,
        error_level: ErrorLevel,
    ) -> Result<EnumDefinition> {
        let definition = context
            .scopes
            .enum_item(&self.enum_scope_path)?
            .definition(context, error_level)?;
        let mapping = definition.type_params().create_mapping(&self.generics)?;
        definition.substitute_params(context, span, &mapping, error_level)
    }

    pub fn try_byte_size(&self, context: Definitions<'_>, span: &Span) -> Result<Option<usize>> {
        self.enum_definition(context, span, ErrorLevel::Detailed)?
            .byte_size(context, span)
    }

    pub fn description_for_error(&self) -> String {
        format!("enum `{}`", self)
    }

    pub fn display_value(
        &self,
        memory: &MemoryRef,
        context: Definitions<'_>,
        span: &Span,
    ) -> Result<String> {
        self.enum_definition(context, span, ErrorLevel::Detailed)?
            .display(memory, context, span)
    }
}

impl fmt::Display for EnumType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.enum_scope_path)?;
        if !self.generics.is_empty() {
            write!(f, "<{}>", self.generics.iter().format(", "))?;
        }
        Ok(())
    }
}
