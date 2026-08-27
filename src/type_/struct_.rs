use {
    crate::{
        ScopePath,
        context::InterpreterContext,
        definitions::StructDefinition,
        error::{ErrorLevel, Result},
        execution::MemoryRef,
        type_::{SEARCHABLE_PLACEHOLDER, Type},
        value::StructValue,
    },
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

    pub fn to_searchable(&self) -> Self {
        Self {
            struct_scope_path: self.struct_scope_path.clone(),
            generics: self
                .generics
                .iter()
                .map(|_| SEARCHABLE_PLACEHOLDER.clone())
                .collect(),
        }
    }

    pub fn struct_definition(
        &self,
        context: &InterpreterContext,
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

    pub fn try_byte_size(
        &self,
        context: &InterpreterContext,
        span: &Span,
    ) -> Result<Option<usize>> {
        self.struct_definition(context, span, ErrorLevel::Detailed)?
            .fields()
            .try_byte_size(context, span)
    }

    pub fn value_from_bytes(
        &self,
        context: &InterpreterContext,
        span: &Span,
        bytes: &[u8],
    ) -> Result<StructValue> {
        let definition = self.struct_definition(context, span, ErrorLevel::Detailed)?;
        let fields = definition.fields().value_from_bytes(context, span, bytes)?;
        Ok(StructValue::new_validated(definition, fields))
    }

    pub fn description_for_error(&self) -> String {
        format!("struct `{}`", self)
    }

    pub fn display(
        &self,
        memory: &MemoryRef,
        context: &InterpreterContext,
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
