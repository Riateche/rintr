use {
    crate::{
        bail,
        definitions::ParamMapping,
        error::{Context, ErrorLevel, Result, unsupported_spanless},
        execution::MemoryRef,
        packages::Definitions,
        type_::Type,
    },
    itertools::Itertools,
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
    ///
    /// A zero-sized element is refused. A slice's length lives in the pointer, and the only
    /// way to recover it from a chunk of memory -- which is what `&[T; N] -> &[T]` and a
    /// slice place both hand over -- is to divide the byte length by this. A zero-sized
    /// element makes that division meaningless, and the count genuinely unrecoverable.
    pub fn element_size(&self, context: Definitions<'_>) -> Result<usize> {
        let size = self.item.byte_size(context)?;
        if size == 0 {
            bail!(unsupported_spanless(
                format!("slice of zero-sized `{}`", self.item),
                ErrorLevel::Detailed,
            ));
        }
        Ok(size)
    }

    /// The space `count` elements occupy.
    pub fn byte_size_for_count(&self, count: usize, context: Definitions<'_>) -> Result<usize> {
        let size = self.element_size(context)?;
        size.checked_mul(count)
            .context(ErrorLevel::Detailed, "slice size overflows `usize`")
    }

    /// How many elements `memory` holds.
    ///
    /// This is the source of a wide pointer's length: memory that holds a slice is exactly
    /// as long as the slice is.
    pub fn element_count(&self, memory: &MemoryRef, context: Definitions<'_>) -> Result<usize> {
        Ok(memory.len() / self.element_size(context)?)
    }

    /// A slice is never sized: `[T]` is only ever reached through a pointer, and the length
    /// that would give it a size is in the pointer rather than in the type.
    pub fn try_byte_size(&self, _context: Definitions<'_>) -> Result<Option<usize>> {
        Ok(None)
    }

    pub fn display_value(&self, memory: &MemoryRef, context: Definitions<'_>) -> Result<String> {
        let size = self.element_size(context)?;
        let count = self.element_count(memory, context)?;
        let mut strings = Vec::with_capacity(count);
        for index in 0..count {
            let start = index * size;
            strings.push(
                self.item
                    .display_value(&memory.slice(start..start + size)?, context)?,
            );
        }
        Ok(format!("[{}]", strings.iter().format(", ")))
    }
}

impl Display for SliceType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "[{}]", self.item)
    }
}
