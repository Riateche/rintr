use {
    crate::{
        PackageId,
        error::{ErrorLevel, Result},
        execution::MemoryRef,
        packages::Definitions,
        type_::Type,
    },
    indexmap::IndexMap,
    proc_macro2::Span,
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
        span: &Span,
        mapping: &IndexMap<Type, Type>,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        Ok(Self::new(
            self.target
                .substitute_params(context, span, mapping, error_level)?,
            self.is_mutable,
        ))
    }

    pub fn description_for_error(&self) -> String {
        format!("type `{}`", self)
    }

    pub fn try_byte_size(&self, _context: Definitions<'_>, _span: &Span) -> Result<Option<usize>> {
        // TODO: wide pointers
        Ok(Some(size_of::<usize>()))
    }

    pub fn display_value(
        &self,
        memory: &MemoryRef,
        context: Definitions<'_>,
        span: &Span,
    ) -> Result<String> {
        let addr = memory.load_value::<usize>()?;
        let size = self.target.byte_size(context, span)?;
        let target_memory = context.memory.load_ref(addr, size)?;
        self.target.display_value(&target_memory, context, span)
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
