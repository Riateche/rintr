use {
    crate::{
        context::InterpreterContext,
        error::{ErrorLevel, Result},
        type_::Type,
    },
    indexmap::IndexMap,
    itertools::Itertools,
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
    std::fmt,
};

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct FnType {
    arguments: Vec<Type>,
    return_type: Type,
}

impl FnType {
    pub fn new(arguments: Vec<Type>, return_type: Type) -> Self {
        Self {
            arguments,
            return_type,
        }
    }

    pub fn arguments(&self) -> &[Type] {
        &self.arguments
    }

    pub fn return_type(&self) -> &Type {
        &self.return_type
    }

    pub fn substitute_params(
        &self,
        context: &InterpreterContext,
        span: &Span,
        mapping: &IndexMap<Type, Type>,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        Ok(Self {
            arguments: self
                .arguments
                .iter()
                .map(|arg| arg.substitute_params(context, span, mapping, error_level))
                .collect::<Result<Vec<_>>>()?,
            return_type: self
                .return_type
                .substitute_params(context, span, mapping, error_level)?,
        })
    }

    pub fn to_searchable(&self) -> Self {
        Self {
            arguments: self
                .arguments
                .iter()
                .map(|arg| arg.to_searchable())
                .collect(),
            return_type: self.return_type.to_searchable(),
        }
    }

    pub fn byte_size(&self) -> Option<usize> {
        Some(size_of::<usize>())
    }
}

impl fmt::Display for FnType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.return_type == Type::UNIT {
            write!(f, "fn({})", self.arguments.iter().format(", "))
        } else {
            write!(
                f,
                "fn({}) -> {}",
                self.arguments.iter().format(", "),
                self.return_type
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_fn_type() {
        let fn_type = FnType {
            arguments: vec![Type::U32, Type::BOOL],
            return_type: Type::UNIT,
        };
        assert_eq!(fn_type.to_string(), "fn(u32, bool)");

        let fn_type = FnType {
            arguments: vec![Type::BOOL],
            return_type: Type::U32,
        };
        assert_eq!(fn_type.to_string(), "fn(bool) -> u32");
    }
}
