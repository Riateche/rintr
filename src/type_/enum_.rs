use {
    crate::{
        ScopePath,
        context::InterpreterContext,
        definitions::EnumDefinition,
        error::{ErrorLevel, Result},
        execution::MemoryRef,
        type_::{SEARCHABLE_PLACEHOLDER, Type},
        value::EnumValue,
    },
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

    pub fn to_searchable(&self) -> Self {
        Self {
            enum_scope_path: self.enum_scope_path.clone(),
            generics: self
                .generics
                .iter()
                .map(|_| SEARCHABLE_PLACEHOLDER.clone())
                .collect(),
        }
    }

    pub fn enum_definition(
        &self,
        context: &InterpreterContext,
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

    pub fn try_byte_size(
        &self,
        context: &InterpreterContext,
        span: &Span,
    ) -> Result<Option<usize>> {
        self.enum_definition(context, span, ErrorLevel::Detailed)?
            .byte_size(context, span)
    }

    pub fn value_from_bytes(
        &self,
        context: &InterpreterContext,
        span: &Span,
        bytes: &[u8],
    ) -> Result<EnumValue> {
        self.enum_definition(context, span, ErrorLevel::Detailed)?
            .value_from_bytes(context, span, bytes)
    }

    pub fn description_for_error(&self) -> String {
        format!("enum `{}`", self)
    }

    pub fn display(
        &self,
        memory: &MemoryRef,
        context: &InterpreterContext,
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
