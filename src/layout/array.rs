//! Arrays and slices: one element after another.

use {
    super::{MemoryLayout, MemoryLayoutKind},
    crate::{
        Context, Error, ErrorId, ErrorLevel, Result,
        packages::Definitions,
        type_::{ArrayType, SliceType, Type},
    },
    serde::{Deserialize, Serialize},
    std::sync::Arc,
};

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ArrayMemoryLayout {
    /// Element count. `None` for a slice, whose count travels in the wide pointer.
    pub len: Option<usize>,
    /// Equal to the item's size, which is why nothing has to pad between elements: a size is
    /// always a multiple of its own alignment, so element `n` is aligned if element 0 is.
    pub stride: usize,
    pub item_type: Type,
    #[serde(with = "serde_rc")]
    pub item_layout: Arc<MemoryLayout>,
}

pub(super) fn slice_layout(
    type_: &SliceType,
    context: Definitions<'_>,
) -> Result<Option<MemoryLayout>> {
    let Some(item_layout) = type_.item().try_memory_layout(context)? else {
        return Ok(None);
    };
    Ok(Some(MemoryLayout {
        size: None,
        alignment: item_layout.alignment,
        is_copy: item_layout.is_copy,
        needs_drop: item_layout.needs_drop,
        drop_impl_method: None,
        // A slice may be empty, so nothing about its elements is guaranteed.
        niche: None,
        is_uninhabited: false,
        kind: MemoryLayoutKind::Array(ArrayMemoryLayout {
            len: None,
            stride: item_layout.size.ok_or_else(|| {
                Error::new_spanless_with_secondary(
                    ErrorId::UnsizedType,
                    format!(
                        "the size for values of {} cannot be known at compilation time",
                        type_.item().description_for_error()
                    ),
                    "slice and array elements must have `Sized` type",
                    ErrorLevel::Detailed,
                )
            })?,
            item_type: type_.item().clone(),
            item_layout,
        }),
    }))
}

pub(super) fn array_layout(
    type_: &ArrayType,
    context: Definitions<'_>,
) -> Result<Option<MemoryLayout>> {
    let Some(item_layout) = type_.item().try_memory_layout(context)? else {
        return Ok(None);
    };
    let item_size = item_layout.size.ok_or_else(|| {
        Error::new_spanless_with_secondary(
            ErrorId::UnsizedType,
            format!(
                "the size for values of {} cannot be known at compilation time",
                type_.item().description_for_error()
            ),
            "slice and array elements must have `Sized` type",
            ErrorLevel::Detailed,
        )
    })?;
    let Some(length) = type_.length_value() else {
        return Ok(None);
    };
    let size = item_size
        .checked_mul(length)
        .context(ErrorLevel::Detailed, "array size overflows `usize`")?;
    Ok(Some(MemoryLayout {
        size: Some(size),
        alignment: item_layout.alignment,
        is_copy: item_layout.is_copy,
        needs_drop: item_layout.needs_drop,
        drop_impl_method: None,
        // `niche` and `is_uninhabited` are inherited from the first element (if any);
        // empty array never has a niche and is always inhabited.
        niche: if length > 0 { item_layout.niche } else { None },
        is_uninhabited: length > 0 && item_layout.is_uninhabited,
        kind: MemoryLayoutKind::Array(ArrayMemoryLayout {
            len: Some(length),
            stride: item_size,
            item_type: type_.item().clone(),
            item_layout,
        }),
    }))
}
