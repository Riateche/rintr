use {
    crate::{
        ErrorLevel, PackageId, Result,
        definitions::ParamMapping,
        execution::MemoryRef,
        packages::Definitions,
        type_::{Type, pointer_byte_size},
    },
    serde::{Deserialize, Serialize},
    std::fmt,
};

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct PointerType {
    target: Box<Type>,
    is_mutable: bool,
}

impl PointerType {
    pub fn new(target: Type, is_mutable: bool) -> Self {
        Self {
            target: Box::new(target),
            is_mutable,
        }
    }

    pub fn description_for_error(&self) -> String {
        format!("type `{}`", self)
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

    pub fn try_byte_size(&self, _context: Definitions<'_>) -> Result<Option<usize>> {
        Ok(Some(pointer_byte_size(&self.target)))
    }

    pub fn display_value(&self, memory: &MemoryRef, _context: Definitions<'_>) -> Result<String> {
        // Only the address: Metadata is normally not shown, not even in `{:p}`.
        let addr = memory.slice(..size_of::<usize>())?.load_value::<usize>()?;
        Ok(format!("0x{addr:x?}"))
    }
}

impl fmt::Display for PointerType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mutability = if self.is_mutable { "mut" } else { "const" };
        write!(f, "*{} {}", mutability, self.target)
    }
}
