use {
    crate::{
        PackageId, ScopePath,
        definitions::StructDefinition,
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
pub struct StructType {
    struct_scope_path: ScopePath,
    generics: Vec<Type>,
}

impl StructType {
    pub fn new(struct_scope_path: ScopePath, generics: Vec<Type>) -> Self {
        Self {
            struct_scope_path,
            generics,
        }
    }

    pub fn struct_scope_path(&self) -> &ScopePath {
        &self.struct_scope_path
    }

    pub fn generics(&self) -> &[Type] {
        &self.generics
    }

    pub fn type_scope_path(&self) -> ScopePath {
        self.struct_scope_path.clone()
    }

    pub fn owner_package(&self) -> &PackageId {
        self.struct_scope_path.package_id()
    }

    pub fn substitute_params(
        &self,
        context: Definitions<'_>,
        span: &Span,
        mapping: &IndexMap<Type, Type>,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        Ok(Self::new(
            self.struct_scope_path.clone(),
            self.generics
                .iter()
                .map(|g| g.substitute_params(context, span, mapping, error_level))
                .collect::<Result<Vec<_>>>()?,
        ))
    }

    pub fn struct_definition(
        &self,
        context: Definitions<'_>,
        span: &Span,
        error_level: ErrorLevel,
    ) -> Result<StructDefinition> {
        let definition = context
            .scopes
            .struct_item(&self.struct_scope_path)?
            .definition(context, error_level)?;
        let mapping = definition.type_params().create_mapping(&self.generics)?;
        definition.substitute_params(context, span, &mapping, error_level)
    }

    pub fn try_byte_size(&self, context: Definitions<'_>, span: &Span) -> Result<Option<usize>> {
        self.struct_definition(context, span, ErrorLevel::Detailed)?
            .fields()
            .try_byte_size(context, span)
    }

    pub fn description_for_error(&self) -> String {
        format!("struct `{}`", self)
    }

    pub fn display_value(
        &self,
        memory: &MemoryRef,
        context: Definitions<'_>,
        span: &Span,
    ) -> Result<String> {
        let definition = self.struct_definition(context, span, ErrorLevel::Detailed)?;
        let fields = definition.fields().display(memory, context, span)?;
        Ok(format!("{}{}", definition.ident(), fields))
    }
}

impl fmt::Display for StructType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.struct_scope_path)?;
        if !self.generics.is_empty() {
            write!(f, "<{}>", self.generics.iter().format(", "))?;
        }
        Ok(())
    }
}
