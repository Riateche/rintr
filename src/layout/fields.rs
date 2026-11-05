//! Fields laid out one after another, as structs, tuples and enum variants have them.

use {
    super::{FieldMemoryLayout, Niche, WrappingRange, align_up, clamped_alignment},
    crate::{Error, ErrorId, ErrorLevel, Result, bail, packages::Definitions, type_::Type},
    std::cmp::max,
    syn::Ident,
};

/// Where a composite's fields sit, before the composite rounds itself up.
pub(super) struct FieldsLayout {
    pub(super) fields: Vec<FieldMemoryLayout>,
    /// How far the fields reach past `initial_offset`, with no trailing padding: only the
    /// caller knows whether `repr(align)` raises the alignment that decides it. `None` if the
    /// last field is unsized.
    pub(super) size: Option<usize>,
    /// The widest field alignment, already clamped by `packed`. At least 1.
    pub(super) alignment: usize,
    /// The fields' niche with the most room, the first of them on a tie as `rustc` picks it.
    pub(super) niche: Option<Niche>,
}

impl FieldsLayout {
    /// [`Self::size`] rounded up to `alignment`, which is what the composite's size is.
    pub(super) fn padded_size(&self, alignment: usize) -> Result<Option<usize>> {
        self.size.map(|size| align_up(size, alignment)).transpose()
    }

    /// A value needs every one of its fields, so a single field without values is enough.
    pub(super) fn is_uninhabited(&self) -> bool {
        self.fields.iter().any(|field| field.layout.is_uninhabited)
    }
}

/// Lay fields out in declaration order, each on its own alignment.
///
/// This is `repr(C)`, used for `repr(Rust)` too: the default layout is unspecified, so one
/// implementation covers both. Fields are never reordered, so a size here can exceed what
/// `rustc` would give the same `repr(Rust)` type.
///
/// Each field may come with the valid range its pattern type declares (`u32 is 1..`),
/// which gives it a niche its type alone does not have.
pub(super) fn fields_layout<'a>(
    fields: impl IntoIterator<Item = (Option<&'a Ident>, &'a Type, Option<WrappingRange>)>,
    is_enum: bool,
    initial_offset: usize,
    packed: Option<usize>,
    context: Definitions<'_>,
) -> Result<Option<FieldsLayout>> {
    let mut fields = fields.into_iter().peekable();
    let mut offset = initial_offset;
    let mut size = Some(0);
    let mut alignment = 1;
    let mut niche = None::<Niche>;
    let mut field_layouts = Vec::new();
    while let Some((field_name, field_type, valid_range)) = fields.next() {
        let Some(item_layout) = field_type.try_memory_layout(context)? else {
            return Ok(None);
        };
        let field_size = item_layout.size;
        // Before the sized/unsized split: an unsized last field still has an offset to be
        // padded to, and an alignment the composite has to honour.
        let field_alignment = clamped_alignment(&item_layout, packed);
        alignment = max(alignment, field_alignment);
        offset = align_up(offset, field_alignment)?;
        let field_niche = match (valid_range, field_size) {
            (Some(valid_range), Some(field_size)) => Niche::new(offset, field_size, valid_range),
            _ => item_layout.niche.map(|niche| niche.shifted(offset)),
        };
        if let Some(field_niche) = field_niche
            && niche.is_none_or(|niche| field_niche.available() > niche.available())
        {
            niche = Some(field_niche);
        }
        field_layouts.push(FieldMemoryLayout {
            name: field_name.cloned(),
            offset,
            type_: field_type.clone(),
            layout: item_layout,
        });
        if let Some(field_size) = field_size {
            offset += field_size;
            size = Some(offset - initial_offset);
        } else if fields.peek().is_none() && !is_enum {
            // Last field is allowed to be unsized.
            size = None;
        } else {
            bail!(Error::new_spanless_with_secondary(
                ErrorId::UnsizedType,
                format!(
                    "the size for values of {} cannot be known at compilation time",
                    field_type.description_for_error()
                ),
                if is_enum {
                    "no field of an enum variant may have a dynamically sized type"
                } else {
                    "only the last element of a tuple may have a dynamically sized type"
                },
                ErrorLevel::Detailed,
            ));
        }
    }
    Ok(Some(FieldsLayout {
        fields: field_layouts,
        size,
        alignment,
        niche,
    }))
}
