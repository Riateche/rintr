use {
    crate::definitions::{EnumDefinition, StructDefinition},
    std::fmt,
};

use itertools::Itertools;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Type {
    Bool,
    Char,
    I8,
    I16,
    I32,
    I64,
    I128,
    U8,
    U16,
    U32,
    U64,
    U128,
    ISize,
    USize,
    F32,
    F64,
    UnstableF128,
    Unit,
    Enum(EnumDefinition),
    Struct(StructDefinition),
    Fn(Box<FnType>),
    Ref { target: Box<Type> },
    RefMut { target: Box<Type> },
    DeferredDeref { target: Box<Type> },
}

impl Type {
    pub fn new_ref(target: Type) -> Type {
        Type::Ref {
            target: Box::new(target),
        }
    }
}

impl fmt::Display for Type {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Type::Unit => write!(f, "()"),
            Type::Bool => write!(f, "bool"),
            Type::Enum(definition) => write!(f, "{definition}"),
            Type::Struct(definition) => write!(f, "{definition}"),
            Type::Fn(fn_type) => write!(f, "{fn_type}"),
            Type::Char => write!(f, "char"),
            Type::I8 => write!(f, "i8"),
            Type::I16 => write!(f, "i16"),
            Type::I32 => write!(f, "i32"),
            Type::I64 => write!(f, "i64"),
            Type::I128 => write!(f, "i128"),
            Type::U8 => write!(f, "u8"),
            Type::U16 => write!(f, "u16"),
            Type::U32 => write!(f, "u32"),
            Type::U64 => write!(f, "u64"),
            Type::U128 => write!(f, "u128"),
            Type::ISize => write!(f, "isize"),
            Type::USize => write!(f, "usize"),
            Type::F32 => write!(f, "f32"),
            Type::F64 => write!(f, "f64"),
            Type::UnstableF128 => write!(f, "f128"),
            Type::Ref { target } => write!(f, "&{target}"),
            Type::RefMut { target } => write!(f, "&mut {target}"),
            // TODO: calculate actual type after dereferencing instead
            Type::DeferredDeref { target } => write!(f, "*{target}"),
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

    pub fn return_type(&self) -> &Type {
        &self.return_type
    }
}

impl fmt::Display for FnType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.return_type == Type::Unit {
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
            arguments: vec![Type::U32, Type::Bool],
            return_type: Type::Unit,
        };
        assert_eq!(fn_type.to_string(), "fn(u32, bool)");

        let fn_type = FnType {
            arguments: vec![Type::Bool],
            return_type: Type::U32,
        };
        assert_eq!(fn_type.to_string(), "fn(bool) -> u32");
    }
}
