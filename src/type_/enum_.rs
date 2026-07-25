use {
    crate::{
        ScopePath,
        context::InterpreterContext,
        type_::{SEARCHABLE_PLACEHOLDER, Type},
        value::EnumValue,
    },
    anyhow::ensure,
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

    pub fn byte_size(
        &self,
        context: &InterpreterContext,
        span: &Span,
    ) -> anyhow::Result<Option<usize>> {
        let enum_definition = context
            .scopes
            .enum_item(&self.enum_scope_path)?
            .definition(context)?;
        enum_definition.byte_size(context, span)
    }

    pub fn value_from_bytes(
        &self,
        context: &InterpreterContext,
        span: &Span,
        bytes: &[u8],
    ) -> anyhow::Result<EnumValue> {
        // TODO: instantiate definition?
        ensure!(
            self.generics.is_empty(),
            "unsupported generic struct from bytes"
        );
        let definition = context
            .scopes
            .enum_item(&self.enum_scope_path)?
            .definition(context)?;
        definition.value_from_bytes(context, span, bytes)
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
