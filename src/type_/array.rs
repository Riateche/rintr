use {
    crate::{
        bail,
        definitions::{ConstParameterValue, ParamMapping},
        error::{Context, ErrorLevel, Result},
        execution::MemoryRef,
        packages::Definitions,
        type_::Type,
    },
    itertools::Itertools,
    serde::{Deserialize, Serialize},
    std::fmt::{self, Display},
};

/// A fixed-size array, `[T; N]`.
///
/// The length is a [`ConstParameterValue`] rather than a `usize` so that `[T; N]` inside a
/// generic body is representable: it stays a `Param` until the call site substitutes it, the
/// same way a const generic argument of a struct does. Everything that needs a real count --
/// the byte size, printing, dropping -- asks for [`Self::element_count`] and is only reachable
/// once substitution has happened.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ArrayType {
    item: Box<Type>,
    length: ConstParameterValue,
}

impl ArrayType {
    pub fn new(item: Type, length: ConstParameterValue) -> Self {
        Self {
            item: Box::new(item),
            length,
        }
    }

    pub fn item(&self) -> &Type {
        &self.item
    }

    pub fn length(&self) -> &ConstParameterValue {
        &self.length
    }

    /// The number of elements, once the length is a concrete `usize`.
    pub fn length_value(&self) -> Option<usize> {
        self.length.as_usize()
    }

    pub fn substitute_params(
        &self,
        context: Definitions<'_>,
        mapping: &ParamMapping,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        Ok(Self::new(
            self.item.substitute_params(context, mapping, error_level)?,
            self.length.substitute_params(mapping),
        ))
    }

    pub fn description_for_error(&self) -> String {
        format!("array `{}`", self)
    }

    /// The offset and size of one element, for projecting into an array's memory.
    pub fn element_layout(&self, context: Definitions<'_>) -> Result<usize> {
        self.item.byte_size(context)
    }

    pub fn try_byte_size(&self, context: Definitions<'_>) -> Result<Option<usize>> {
        // A length that is still a parameter makes the array unsized for now, exactly as an
        // un-substituted type parameter does. Substitution is what makes it measurable.
        let (Some(item_size), Some(count)) =
            (self.item.try_byte_size(context)?, self.length_value())
        else {
            return Ok(None);
        };
        let Some(size) = item_size.checked_mul(count) else {
            bail!(ErrorLevel::Detailed, "size of `{}` overflows `usize`", self);
        };
        Ok(Some(size))
    }

    pub fn display_value(&self, memory: &MemoryRef, context: Definitions<'_>) -> Result<String> {
        let count = self
            .length_value()
            .context(ErrorLevel::Detailed, "array length is not a concrete value")?;
        let size = self.element_layout(context)?;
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

impl Display for ArrayType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "[{}; {}]", self.item, self.length)
    }
}
