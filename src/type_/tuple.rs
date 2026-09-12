use {
    crate::{
        bail,
        definitions::ParamMapping,
        error::{ErrorLevel, Result, WithErrSpan},
        execution::MemoryRef,
        packages::Definitions,
        type_::Type,
    },
    derive_more::From,
    itertools::Itertools,
    serde::{Deserialize, Serialize},
    std::fmt,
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

    pub fn substitute_params(
        &self,
        context: Definitions<'_>,
        mapping: &ParamMapping,
        error_level: ErrorLevel,
    ) -> Result<TupleType> {
        Ok(TupleType(
            self.0
                .iter()
                .map(|t| t.substitute_params(context, mapping, error_level))
                .collect::<Result<Vec<_>>>()?,
        ))
    }

    pub fn description_for_error(&self) -> String {
        format!("tuple `{}`", self)
    }

    pub fn try_byte_size(&self, context: Definitions<'_>) -> Result<Option<usize>> {
        let mut sum = 0;
        for field in &self.0 {
            let Some(field_size) = field.try_byte_size(context)? else {
                return Ok(None);
            };
            sum += field_size;
        }
        Ok(Some(sum))
    }

    pub fn field_index(&self, member: &syn::Member) -> Result<usize> {
        self.field_index_inner(member).or_err_span(member)
    }

    fn field_index_inner(&self, member: &syn::Member) -> Result<usize> {
        let syn::Member::Unnamed(index) = member else {
            bail!(ErrorLevel::Detailed, "field kind mismatch");
        };
        let index = index.index.try_into().map_err(|_| {
            crate::Error::new_spanless(
                crate::ErrorId::Internal,
                "invalid tuple index",
                ErrorLevel::Detailed,
            )
        })?;
        if index >= self.0.len() {
            bail!(ErrorLevel::Detailed, "no such field");
        }
        Ok(index)
    }

    pub fn display_value(&self, memory: &MemoryRef, context: Definitions<'_>) -> Result<String> {
        let mut pos = 0;
        let mut strings = Vec::new();
        for type_ in &self.0 {
            let size = type_.byte_size(context)?;
            strings.push(type_.display_value(&memory.slice(pos..pos + size)?, context)?);
            pos += size;
        }
        // A one-element tuple keeps its trailing comma, matching the `Display` impl
        // above: `(1)` would read as a parenthesized value rather than a tuple.
        Ok(format!(
            "({}{})",
            strings.iter().format(", "),
            if strings.len() == 1 { "," } else { "" },
        ))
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
