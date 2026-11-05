//! Unions: every field at offset 0.

use {
    super::{
        FieldMemoryLayout, MemoryLayout, MemoryLayoutKind, align_up, clamped_alignment,
        ensure_layout_is_supported, raised_alignment,
    },
    crate::{
        Error, ErrorId, ErrorLevel, Result,
        definitions::Knowns,
        execution::find_drop_impl_fn,
        packages::Definitions,
        type_::{Type, UnionType},
    },
    serde::{Deserialize, Serialize},
    std::cmp::max,
};

/// Every field starts at offset 0 and the whole is as wide as the widest of them, rounded up
/// to the union's own alignment.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct UnionMemoryLayout {
    pub fields: Vec<FieldMemoryLayout>,
}

pub(super) fn union_layout(
    type_: &Type,
    union_type: &UnionType,
    context: Definitions<'_>,
) -> Result<Option<MemoryLayout>> {
    let definition = union_type.union_definition(context, &Knowns::EMPTY, ErrorLevel::Detailed)?;
    let repr = definition.repr();
    ensure_layout_is_supported(&repr)?;
    let mut field_layouts = Vec::new();
    let mut size = 0;
    let mut alignment = 1;
    for field in definition.fields().fields() {
        let Some(layout) = field.type_().try_memory_layout(context)? else {
            return Ok(None);
        };
        let field_size = layout.size.ok_or_else(|| {
            Error::new_spanless_with_secondary(
                ErrorId::UnsizedType,
                format!(
                    "the size for values of {} cannot be known at compilation time",
                    field.type_().description_for_error()
                ),
                "no field of a union may have a dynamically sized type",
                ErrorLevel::Detailed,
            )
        })?;
        size = max(size, field_size);
        alignment = max(alignment, clamped_alignment(&layout, repr.packed));
        field_layouts.push(FieldMemoryLayout {
            name: field.ident().cloned(),
            offset: 0,
            type_: field.type_().clone(),
            layout,
        });
    }
    let drop_impl_method = find_drop_impl_fn(context, type_, &Knowns::EMPTY, ErrorLevel::Detailed)?;
    let alignment = raised_alignment(alignment, &repr);

    Ok(Some(MemoryLayout {
        size: Some(align_up(size, alignment)?),
        alignment,
        // Same as a struct or enum: nominal, i.e. an explicit `Copy` impl is required.
        is_copy: context.is_copy(type_, &Knowns::EMPTY),
        // Deliberately not derived from the fields, unlike every other kind here:
        // nothing knows which field is live, so a union's fields are never
        // dropped automatically and only its own `Drop` impl can be called.
        needs_drop: drop_impl_method.is_some(),
        drop_impl_method,
        // Any bit pattern may be another field's value, so none is invalid.
        niche: None,
        is_uninhabited: false,
        kind: MemoryLayoutKind::Union(UnionMemoryLayout {
            fields: field_layouts,
        }),
    }))
}
