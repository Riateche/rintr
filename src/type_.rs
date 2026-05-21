use std::fmt;

pub enum Type {
    U32,
    Bool,
}

impl fmt::Display for Type {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Type::U32 => write!(f, "u32"),
            Type::Bool => write!(f, "bool"),
        }
    }
}
