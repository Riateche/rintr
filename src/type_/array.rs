use {
    crate::{
        definitions::{ConstParameterValue, SubstitutionContext},
        error::{Context, ErrorLevel, Result},
        execution::MemoryRef,
        layout::MemoryLayout,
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

    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        Ok(Self::new(
            self.item.substitute_params(context)?,
            self.length.substitute_params(context.mapping),
        ))
    }

    pub fn description_for_error(&self) -> String {
        format!("array `{}`", self)
    }

    pub fn display_value(
        &self,
        layout: &MemoryLayout,
        memory: &MemoryRef,
        context: Definitions<'_>,
    ) -> Result<String> {
        let array_layout = layout
            .kind
            .as_array()
            .context(ErrorLevel::Detailed, "array memory layout kind mismatch")?;
        let count = array_layout
            .len
            .context(ErrorLevel::Detailed, "array length is not a concrete value")?;
        let mut strings = Vec::with_capacity(count);
        for index in 0..count {
            let start = index * array_layout.stride;
            strings.push(
                array_layout
                    .item_type
                    .display_value(&memory.slice(start..start + array_layout.stride)?, context)?,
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
