use {crate::definitions::EnumDefinition, std::fmt};

use itertools::Itertools;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[expect(clippy::large_enum_variant)] // TODO: fix
pub enum Type {
    U32,
    Unit,
    Bool,
    Enum(EnumDefinition),
    Fn(Box<FnType>),
}

impl fmt::Display for Type {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Type::U32 => write!(f, "u32"),
            Type::Unit => write!(f, "unit"),
            Type::Bool => write!(f, "bool"),
            Type::Enum(name) => write!(f, "{name}"),
            Type::Fn(fn_type) => fn_type.fmt(f),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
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

    #[expect(dead_code)]
    pub fn return_type(&self) -> &Type {
        &self.return_type
    }
}

impl fmt::Display for FnType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "fn({}) -> {}",
            self.arguments.iter().format(", "),
            self.return_type
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_fn_type() {
        let fn_type = FnType {
            arguments: vec![Type::U32, Type::Bool],
            return_type: Type::Unit,
        };
        assert_eq!(fn_type.to_string(), "fn(u32, bool) -> unit");
    }
}
