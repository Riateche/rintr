use {
    crate::{
        Context, bail,
        context::InterpreterContext,
        error::{ErrorLevel, Result},
        execution::MemoryRef,
        type_::Type,
    },
    cadd::convert::IntoType,
    derive_more::From,
    indexmap::IndexMap,
    itertools::Itertools,
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
    std::fmt,
    syn::spanned::Spanned,
};

#[derive(Debug, Clone, PartialEq, Eq, Hash, From, Serialize, Deserialize)]
pub struct TupleType(Vec<Type>);

impl TupleType {
    pub const UNIT: Self = Self(Vec::new());

    pub fn new(fields: Vec<Type>) -> Self {
        Self(fields)
    }

    pub fn fields(&self) -> &[Type] {
        &self.0
    }

    pub fn has_type_params(&self) -> bool {
        self.0.iter().any(|t| t.has_type_params())
    }

    pub fn substitute_params(
        &self,
        context: &InterpreterContext,
        span: &Span,
        mapping: &IndexMap<Type, Type>,
        error_level: ErrorLevel,
    ) -> Result<TupleType> {
        Ok(TupleType(
            self.0
                .iter()
                .map(|t| t.substitute_params(context, span, mapping, error_level))
                .collect::<Result<Vec<_>>>()?,
        ))
    }

    pub fn to_searchable(&self) -> Self {
        TupleType(self.0.iter().map(|t| t.to_searchable()).collect())
    }

    pub fn description_for_error(&self) -> String {
        format!("tuple `{}`", self)
    }

    pub fn try_byte_size(
        &self,
        context: &InterpreterContext,
        span: &Span,
    ) -> Result<Option<usize>> {
        let mut sum = 0;
        for field in &self.0 {
            let Some(field_size) = field.try_byte_size(context, span)? else {
                return Ok(None);
            };
            sum += field_size;
        }
        Ok(Some(sum))
    }

    pub fn field_offset(&self, field: &syn::Member, context: &InterpreterContext) -> Result<usize> {
        let syn::Member::Unnamed(index) = field else {
            bail!(ErrorLevel::Detailed, "field kind mismatch");
        };
        let index = index
            .index
            .cinto_type::<usize>()
            .context(ErrorLevel::Detailed, "invalid index")?;
        if index >= self.0.len() {
            bail!(ErrorLevel::Detailed, "no such field");
        }
        let mut pos = 0;
        for type_ in &self.0[..index] {
            pos += type_.byte_size(context, &field.span())?;
        }
        Ok(pos)
    }

    pub fn display(
        &self,
        memory: &MemoryRef,
        context: &InterpreterContext,
        span: &Span,
    ) -> Result<String> {
        let mut pos = 0;
        let mut strings = Vec::new();
        for type_ in &self.0 {
            let size = type_.byte_size(context, span)?;
            strings.push(type_.display(&memory.slice(pos..pos + size)?, context, span)?);
            pos += size;
        }
        Ok(format!("({})", strings.iter().format(", ")))
    }
}

impl fmt::Display for TupleType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "({}{})",
            self.0.iter().format(", "),
            if self.0.len() == 1 { "," } else { "" },
        )
    }
}
