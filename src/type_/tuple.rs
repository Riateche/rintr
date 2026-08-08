use {
    crate::{context::InterpreterContext, error::ErrorLevel, type_::Type},
    derive_more::From,
    indexmap::IndexMap,
    itertools::Itertools,
    proc_macro2::Span,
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

    pub fn has_type_params(&self) -> bool {
        self.0.iter().any(|t| t.has_type_params())
    }

    pub fn substitute_params(
        &self,
        context: &InterpreterContext,
        span: &Span,
        mapping: &IndexMap<Type, Type>,
        error_level: ErrorLevel,
    ) -> anyhow::Result<TupleType> {
        Ok(TupleType(
            self.0
                .iter()
                .map(|t| t.substitute_params(context, span, mapping, error_level))
                .collect::<anyhow::Result<Vec<_>>>()?,
        ))
    }

    pub fn to_searchable(&self) -> Self {
        TupleType(self.0.iter().map(|t| t.to_searchable()).collect())
    }

    pub fn description_for_error(&self) -> String {
        format!("tuple `{}`", self)
    }

    pub fn byte_size(
        &self,
        context: &InterpreterContext,
        span: &Span,
    ) -> anyhow::Result<Option<usize>> {
        let mut sum = 0;
        for field in &self.0 {
            let Some(field_size) = field.byte_size(context, span)? else {
                return Ok(None);
            };
            sum += field_size;
        }
        Ok(Some(sum))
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
