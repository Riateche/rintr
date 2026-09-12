use {
    crate::{
        PackageId,
        definitions::ParamMapping,
        error::{ErrorLevel, Result},
        execution::MemoryRef,
        packages::Definitions,
        type_::Type,
    },
    serde::{Deserialize, Serialize},
    std::fmt::{self, Display},
};

/// A shared (`&T`) or mutable (`&mut T`) reference.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct RefType {
    target: Box<Type>,
    is_mutable: bool,
}

impl RefType {
    pub fn new(target: Type, is_mutable: bool) -> Self {
        Self {
            target: Box::new(target),
            is_mutable,
        }
    }

    pub fn target(&self) -> &Type {
        &self.target
    }

    pub fn is_mutable(&self) -> bool {
        self.is_mutable
    }

    pub fn owner_package(&self) -> &PackageId {
        self.target.owner_package()
    }

    pub fn substitute_params(
        &self,
        context: Definitions<'_>,
        mapping: &ParamMapping,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        Ok(Self::new(
            self.target
                .substitute_params(context, mapping, error_level)?,
            self.is_mutable,
        ))
    }

    pub fn description_for_error(&self) -> String {
        format!("type `{}`", self)
    }

    pub fn try_byte_size(&self, _context: Definitions<'_>) -> Result<Option<usize>> {
        // TODO: wide pointers
        Ok(Some(size_of::<usize>()))
    }

    pub fn display_value(&self, memory: &MemoryRef, context: Definitions<'_>) -> Result<String> {
        let addr = memory.load_value::<usize>()?;
        let size = self.target.byte_size(context)?;
        let target_memory = context.memory.load_ref(addr, size)?;
        self.target.display_value(&target_memory, context)
    }
}

impl Display for RefType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.is_mutable {
            write!(f, "&mut {}", self.target)
        } else {
            write!(f, "&{}", self.target)
        }
    }
}
