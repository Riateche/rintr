use {
    crate::{
        bail,
        definitions::ParamMapping,
        error::{Context, ErrorLevel, Result},
        execution::MemoryRef,
        packages::Definitions,
        type_::Type,
    },
    serde::{Deserialize, Serialize},
    std::fmt::{self, Display},
};

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SliceType {
    item: Box<Type>,
}

impl SliceType {
    pub fn new(item: Type) -> Self {
        Self {
            item: Box::new(item),
        }
    }

    pub fn item(&self) -> &Type {
        &self.item
    }

    pub fn substitute_params(
        &self,
        context: Definitions<'_>,
        mapping: &ParamMapping,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        Ok(Self::new(self.item.substitute_params(
            context,
            mapping,
            error_level,
        )?))
    }

    pub fn description_for_error(&self) -> String {
        format!("slice `{}`", self)
    }

    /// The size of one element, and the stride between them.
    pub fn element_size(&self, context: Definitions<'_>) -> Result<usize> {
        self.item.byte_size(context)
    }

    /// The space `count` elements occupy.
    pub fn byte_size_for_count(&self, count: usize, context: Definitions<'_>) -> Result<usize> {
        self.element_size(context)?
            .checked_mul(count)
            .context(ErrorLevel::Detailed, "slice size overflows `usize`")
    }

    /// A slice is never sized: `[T]` is only ever reached through a pointer, and the length
    /// that would give it a size is in the pointer rather than in the type.
    pub fn try_byte_size(&self, _context: Definitions<'_>) -> Result<Option<usize>> {
        Ok(None)
    }

    /// Never called: following a pointer to a slice produces a place typed `[T; n]`, not
    /// `[T]`, so that the length survives. See [`load_pointee`](crate::type_::load_pointee).
    pub fn display_value(&self, _memory: &MemoryRef, _context: Definitions<'_>) -> Result<String> {
        bail!(
            ErrorLevel::Detailed,
            "cannot display `{self}`: a slice place should carry its length as `[{}; n]`",
            self.item
        )
    }
}

impl Display for SliceType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "[{}]", self.item)
    }
}
