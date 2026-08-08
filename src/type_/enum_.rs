use {
    crate::{
        ScopePath,
        context::InterpreterContext,
        definitions::EnumDefinition,
        error::{Error, ErrorLevel, Result},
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
            .enum_item(&self.enum_scope_path)
            .map_err(Error::from_anyhow_shim)?
            .definition(context, error_level)
            .map_err(Error::from_anyhow_shim)?;
        let mapping = definition
            .type_params()
            .create_mapping(&self.generics)
            .map_err(Error::from_anyhow_shim)?;
        definition
            .substitute_params(context, span, &mapping, error_level)
            .map_err(Error::from_anyhow_shim)
    }

    pub fn byte_size(&self, context: &InterpreterContext, span: &Span) -> Result<Option<usize>> {
        self.enum_definition(context, span, ErrorLevel::Detailed)?
            .byte_size(context, span)
            .map_err(Error::from_anyhow_shim)
    }

    pub fn value_from_bytes(
        &self,
        context: &InterpreterContext,
        span: &Span,
        bytes: &[u8],
    ) -> Result<EnumValue> {
        self.enum_definition(context, span, ErrorLevel::Detailed)?
            .value_from_bytes(context, span, bytes)
            .map_err(Error::from_anyhow_shim)
    }

    pub fn description_for_error(&self) -> String {
        format!("enum `{}`", self)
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
