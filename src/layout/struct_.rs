//! Structs and tuples: fields one after another, and a niche from any of them.

use {
    super::{
        FieldMemoryLayout, MemoryLayout, MemoryLayoutKind, Niche, WrappingRange,
        ensure_layout_is_supported,
        fields::{FieldsLayout, fields_layout},
        niche::max_scalar_value,
        raised_alignment,
    },
    crate::{
        ErrorLevel, Result, bail,
        definitions::Knowns,
        error::unsupported_spanless,
        execution::find_drop_impl_fn,
        packages::Definitions,
        type_::{NumericType, StructType, TupleType, Type},
        well_known::WELL_KNOWN,
    },
    serde::{Deserialize, Serialize},
};

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct StructOrTupleMemoryLayout {
    pub fields: Vec<FieldMemoryLayout>,
}

pub(super) fn tuple_layout(
    type_: &TupleType,
    context: Definitions<'_>,
) -> Result<Option<MemoryLayout>> {
    // A tuple cannot have `repr` attributes, so it is laid out like a
    // `repr(Rust)` struct -- which here currently is the same as `repr(C)`.
    let Some(fields) = fields_layout(
        type_.fields().iter().map(|f| (None, f, None)),
        false,
        0,
        None,
        context,
    )?
    else {
        return Ok(None);
    };
    Ok(Some(MemoryLayout {
        size: fields.padded_size(fields.alignment)?,
        alignment: fields.alignment,
        is_copy: fields.fields.iter().all(|item| item.layout.is_copy),
        needs_drop: fields.fields.iter().any(|item| item.layout.needs_drop),
        drop_impl_method: None,
        niche: fields.niche,
        is_uninhabited: fields.is_uninhabited(),
        kind: MemoryLayoutKind::StructOrTuple(StructOrTupleMemoryLayout {
            fields: fields.fields,
        }),
    }))
}

pub(super) fn struct_layout(
    type_: &Type,
    struct_type: &StructType,
    context: Definitions<'_>,
) -> Result<Option<MemoryLayout>> {
    let definition =
        struct_type.struct_definition(context, &Knowns::EMPTY, ErrorLevel::Detailed)?;
    let repr = definition.repr();
    ensure_layout_is_supported(&repr)?;
    let Some(fields) = fields_layout(
        definition
            .fields()
            .fields()
            .map(|f| (f.ident(), f.type_(), f.valid_range())),
        false,
        0,
        repr.packed,
        context,
    )?
    else {
        return Ok(None);
    };
    let niche = match definition.scalar_valid_range() {
        Some(valid_range) => {
            restricted_scalar_niche(&definition.description_for_error(), &fields, valid_range)?
        }
        None => fields.niche,
    };
    let drop_impl_method = find_drop_impl_fn(context, type_, &Knowns::EMPTY, ErrorLevel::Detailed)?;
    let alignment = raised_alignment(fields.alignment, &repr);
    // The whole point of `ManuallyDrop<T>`: the compiler never drops the `T` inside it.
    let needs_drop = struct_type.struct_scope_path() != &WELL_KNOWN.types.manually_drop
        && (drop_impl_method.is_some() || fields.fields.iter().any(|item| item.layout.needs_drop));

    Ok(Some(MemoryLayout {
        size: fields.padded_size(alignment)?,
        alignment,
        // Same as enum: nominal types take `Copy` from the impl.
        is_copy: context.is_copy(type_, &Knowns::EMPTY),
        needs_drop,
        drop_impl_method,
        niche,
        is_uninhabited: fields.is_uninhabited(),
        kind: MemoryLayoutKind::StructOrTuple(StructOrTupleMemoryLayout {
            fields: fields.fields,
        }),
    }))
}

/// The niche of a struct declaring `#[rustc_layout_scalar_valid_range_start/end]` (e.g. `NonNull`):
/// its one non-zero-sized field is a scalar, and the attribute narrows the
/// values it may hold.
fn restricted_scalar_niche(
    description: &str,
    fields: &FieldsLayout,
    valid_range: (Option<u128>, Option<u128>),
) -> Result<Option<Niche>> {
    let mut sized = fields
        .fields
        .iter()
        .filter(|field| field.layout.size != Some(0));
    let (Some(field), None) = (sized.next(), sized.next()) else {
        bail!(unsupported_spanless(
            format!("a valid range on {description}, which is not a single scalar"),
            ErrorLevel::Detailed,
        ));
    };
    // A wide pointer's range is its address's, the first word.
    let size = match &field.type_ {
        Type::Pointer(_) | Type::Ref(_) | Type::Fn(_) => size_of::<usize>(),
        Type::Numeric(NumericType::Integer(type_)) => type_.byte_size(),
        _ => bail!(unsupported_spanless(
            format!("a valid range on {description}, which is not a single scalar"),
            ErrorLevel::Detailed,
        )),
    };
    let (start, end) = valid_range;
    Ok(Niche::new(
        field.offset,
        size,
        WrappingRange {
            start: start.unwrap_or(0),
            end: end.unwrap_or(max_scalar_value(size)),
        },
    ))
}
