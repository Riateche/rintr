use {
    crate::{
        definitions::SubstitutionContext, error::Result, execution::MemoryRef,
        packages::Definitions, type_::Type,
    },
    itertools::Itertools,
    serde::{Deserialize, Serialize},
    std::fmt,
};

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct FnType {
    arguments: Vec<Type>,
    return_type: Box<Type>,
    /// Whether this is an `unsafe fn`: calling a value of this type is an unsafe operation.
    is_unsafe: bool,
}

impl FnType {
    /// A safe function type. See [`with_unsafe`](Self::with_unsafe).
    pub fn new(arguments: Vec<Type>, return_type: Type) -> Self {
        Self {
            arguments,
            return_type: Box::new(return_type),
            is_unsafe: false,
        }
    }

    pub fn with_unsafe(mut self, is_unsafe: bool) -> Self {
        self.is_unsafe = is_unsafe;
        self
    }

    pub fn is_unsafe(&self) -> bool {
        self.is_unsafe
    }

    pub fn description_for_error(&self) -> String {
        format!("type `{}`", self)
    }

    pub fn arguments(&self) -> &[Type] {
        &self.arguments
    }

    pub fn return_type(&self) -> &Type {
        &self.return_type
    }

    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        Ok(Self::new(
            self.arguments
                .iter()
                .map(|arg| arg.substitute_params(context))
                .collect::<Result<Vec<_>>>()?,
            self.return_type.substitute_params(context)?,
        )
        .with_unsafe(self.is_unsafe))
    }

    pub fn display_value(&self, memory: &MemoryRef, _context: Definitions<'_>) -> Result<String> {
        let addr = memory.load_value::<usize>()?;
        Ok(format!("0x{addr:x?}"))
    }
}

impl fmt::Display for FnType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.is_unsafe {
            write!(f, "unsafe ")?;
        }
        write!(f, "fn({})", self.arguments.iter().format(", "))?;
        if *self.return_type != Type::UNIT {
            write!(f, " -> {}", self.return_type)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_fn_type() {
        let fn_type = FnType::new(vec![Type::U32, Type::BOOL], Type::UNIT);
        assert_eq!(fn_type.to_string(), "fn(u32, bool)");

        let fn_type = FnType::new(vec![Type::BOOL], Type::U32);
        assert_eq!(fn_type.to_string(), "fn(bool) -> u32");

        let fn_type = fn_type.with_unsafe(true);
        assert_eq!(fn_type.to_string(), "unsafe fn(bool) -> u32");
    }
}
