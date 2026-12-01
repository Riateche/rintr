//! Enums: which variant a value holds, recorded in a tag of its own, in a niche, or not at all.

use {
    super::{
        FieldMemoryLayout, MemoryLayout, MemoryLayoutKind, Niche, WrappingRange, align_up,
        ensure_layout_is_supported,
        fields::fields_layout,
        niche::{max_scalar_value, scalar_from_bytes},
        raised_alignment,
    },
    crate::{
        Context, ErrorLevel, Result,
        definitions::{EnumDefinition, EnumVariantDefinition, Knowns, Repr, ReprKind},
        execution::{MemoryRef, find_drop_impl_fn},
        packages::Definitions,
        type_::{EnumType, Type},
    },
    itertools::Itertools,
    serde::{Deserialize, Serialize},
    std::{
        cmp::{Ordering, max},
        ops::Range,
    },
};

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct EnumMemoryLayout {
    pub tag: EnumTag,
    /// Every declared variant, in declaration order, so a variant index is a position here.
    pub variants: Vec<VariantMemoryLayout>,
}

/// How an enum value records which of its variants it holds.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum EnumTag {
    /// Tag is not stored: only one variant (identified by `variant_index`) can ever appear in the value.
    /// This is the case for an enum with a single variant, or
    /// a `repr(Rust)` enum whose other variants are uninhabited and zero-sized.
    None { variant_index: usize },
    /// Tag is stored on its own in the `byte_range`, matching the variant's [`VariantMemoryLayout::tag`].
    Direct { byte_range: Range<usize> },
    /// The tag lives in a niche of a variant's fields. That variant is identified by `untagged_variant_index`.
    /// If data at `byte_range` matches [`VariantMemoryLayout::tag`] of another variant, the enum value
    /// holds that variant. Otherwise, the enum value holds the variant at `untagged_variant_index`.
    Niche {
        byte_range: Range<usize>,
        untagged_variant_index: usize,
    },
}

impl EnumTag {
    pub fn byte_range(&self) -> Option<Range<usize>> {
        match self {
            EnumTag::None { .. } => None,
            EnumTag::Direct { byte_range } | EnumTag::Niche { byte_range, .. } => {
                Some(byte_range.clone())
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct VariantMemoryLayout {
    pub variant: EnumVariantDefinition,
    /// What [`EnumTag::byte_range`] holds when this variant is active. `None` when nothing
    /// has to be written: the tagless and untagged variants, and a variant that can never
    /// be constructed.
    pub tag: Option<Vec<u8>>,
    /// Offsets are within the whole enum value, so they already step over any tag.
    pub fields: Vec<FieldMemoryLayout>,
}

impl EnumMemoryLayout {
    /// The variant `value` holds, read from its tag.
    pub fn active_variant(&self, value: &MemoryRef) -> Result<&VariantMemoryLayout> {
        let index = match &self.tag {
            EnumTag::None {
                variant_index: variant,
            } => *variant,
            EnumTag::Direct { byte_range } => self
                .variant_with_tag(&value.slice(byte_range.clone())?)?
                .context(ErrorLevel::Detailed, "invalid discriminant value")?,
            EnumTag::Niche {
                byte_range,
                untagged_variant_index: untagged_variant,
            } => self
                .variant_with_tag(&value.slice(byte_range.clone())?)?
                .unwrap_or(*untagged_variant),
        };
        self.variants
            .get(index)
            .context(ErrorLevel::Detailed, "empty enum encountered at run time")
    }

    /// [`Self::active_variant`] of a value that some fields may have been moved out of,
    /// which leaves their bytes uninitialized.
    ///
    /// Moving out can take a niche tag with it: the niche is inside a field of the untagged
    /// variant. No other variant's fields overlap the niche, and a tag of its own is never
    /// overlapped at all, so a niche tag that is gone can only mean the untagged variant.
    pub fn active_variant_after_moves(&self, value: &MemoryRef) -> Result<&VariantMemoryLayout> {
        if let EnumTag::Niche {
            byte_range,
            untagged_variant_index: untagged_variant,
        } = &self.tag
            && !value.slice(byte_range.clone())?.is_initialized()?
        {
            return self
                .variants
                .get(*untagged_variant)
                .context(ErrorLevel::Detailed, "invalid variant index");
        }
        self.active_variant(value)
    }

    /// Record in `value` that it holds the variant at `variant_index`.
    ///
    /// Only the tag is written, so it is safe to call before or after the fields: no field
    /// of the variant overlaps the bytes its tag takes.
    pub fn write_tag(&self, variant_index: usize, value: &MemoryRef) -> Result<()> {
        let variant = self
            .variants
            .get(variant_index)
            .context(ErrorLevel::Detailed, "invalid variant index")?;
        if let (Some(tag), Some(byte_range)) = (&variant.tag, self.tag.byte_range()) {
            value.slice(byte_range)?.set_from_slice(tag)?;
        }
        Ok(())
    }

    fn variant_with_tag(&self, tag: &MemoryRef) -> Result<Option<usize>> {
        for (index, variant) in self.variants.iter().enumerate() {
            if let Some(bytes) = &variant.tag
                && tag.data_equals_slice(bytes)?
            {
                return Ok(Some(index));
            }
        }
        Ok(None)
    }
}

pub(super) fn enum_memory_layout(
    type_: &Type,
    enum_type: &EnumType,
    context: Definitions<'_>,
) -> Result<Option<MemoryLayout>> {
    let definition = enum_type.enum_definition(context, &Knowns::EMPTY, ErrorLevel::Detailed)?;
    let Some(layout) = enum_layout_draft(&definition, context)? else {
        return Ok(None);
    };
    let drop_impl_method = find_drop_impl_fn(context, type_, &Knowns::EMPTY, ErrorLevel::Detailed)?;
    Ok(Some(MemoryLayout {
        size: Some(layout.size),
        alignment: layout.alignment,
        // Nominal, so `Copy` is whatever the impl says -- unlike a tuple or an
        // array, all-`Copy` fields do not make a struct or enum `Copy`.
        is_copy: context.is_copy(type_, &Knowns::EMPTY),
        needs_drop: drop_impl_method.is_some()
            || layout
                .enum_
                .variants
                .iter()
                .any(|variant| variant.fields.iter().any(|item| item.layout.needs_drop)),
        drop_impl_method,
        niche: layout.niche,
        is_uninhabited: layout.is_uninhabited,
        kind: MemoryLayoutKind::Enum(layout.enum_),
    }))
}

/// What [`enum_layout`] works out by arranging the variants. The rest of the enum's
/// [`MemoryLayout`] -- `is_copy`, `needs_drop`, `drop_impl_method` -- comes from its impls,
/// so the caller fills it in.
struct EnumLayoutDraft {
    enum_: EnumMemoryLayout,
    size: usize,
    alignment: usize,
    niche: Option<Niche>,
    is_uninhabited: bool,
}

impl EnumLayoutDraft {
    fn available_niche(&self) -> u128 {
        self.niche.map_or(0, |niche| niche.available())
    }
}

/// One variant laid out on its own, like a struct would be: from offset 0, or from the end
/// of the tag that precedes its fields.
struct VariantFields {
    fields: Vec<FieldMemoryLayout>,
    /// Where the fields end, padded to `alignment`.
    size: usize,
    alignment: usize,
    niche: Option<Niche>,
    is_uninhabited: bool,
}

impl VariantFields {
    /// Uninhabited and zero-sized: such a variant can never be constructed and has nothing
    /// to store, so it needs no tag value of its own. `Err(Infallible)` is one.
    fn is_uninhabited_and_zero_sized(&self) -> bool {
        self.is_uninhabited && self.fields.iter().all(|field| field.layout.size == Some(0))
    }

    fn shifted_fields(&self, by: usize) -> Vec<FieldMemoryLayout> {
        self.fields
            .iter()
            .map(|field| FieldMemoryLayout {
                offset: field.offset + by,
                ..field.clone()
            })
            .collect()
    }
}

/// Every variant laid out like a struct whose fields start at `initial_offset`.
///
/// `None` if the layout of a field is not known yet.
fn variant_fields(
    variant_definitions: &[EnumVariantDefinition],
    initial_offset: usize,
    repr: &Repr,
    context: Definitions<'_>,
) -> Result<Option<Vec<VariantFields>>> {
    let mut variants = Vec::new();
    for variant in variant_definitions {
        let Some(fields) = fields_layout(
            variant
                .fields()
                .fields()
                .map(|f| (f.ident(), f.type_(), f.valid_range())),
            true,
            initial_offset,
            repr.packed,
            context,
        )?
        else {
            return Ok(None);
        };
        let size = fields
            .size
            .context(ErrorLevel::Detailed, "enums are always sized")?;
        variants.push(VariantFields {
            size: align_up(initial_offset + size, fields.alignment)?,
            alignment: fields.alignment,
            niche: fields.niche,
            is_uninhabited: fields.is_uninhabited(),
            fields: fields.fields,
        });
    }
    Ok(Some(variants))
}

/// Create an enum layout draft based on its contents.
///
/// A `repr(Rust)` enum with a single variant that can be held has no tag at all. Otherwise
/// two layouts are built -- one with a tag of its own, one that hides the tag in a niche of
/// the largest variant -- and the smaller is taken; on a tie, whichever leaves the larger
/// niche for an enclosing enum. `repr(C)` and `repr(int)` enums always get the tagged one.
///
/// Compatible with `rustc_abi::layout_of_enum` does, apart from field reordering.
fn enum_layout_draft(
    definition: &EnumDefinition,
    context: Definitions<'_>,
) -> Result<Option<EnumLayoutDraft>> {
    let repr = definition.repr();
    ensure_layout_is_supported(&repr)?;
    let variant_definitions = definition.variants();
    let Some(variants) = variant_fields(&variant_definitions, 0, &repr, context)? else {
        return Ok(None);
    };
    let fixed_layout = repr.kind == ReprKind::C || repr.integer.is_some();
    // A primitive representation without `C` is a union of `repr(C)` structs that each
    // start with the tag, so a variant's fields follow the tag on their own alignment
    // rather than on the widest one in the enum.
    let variants_after_tag = if repr.integer.is_some() && repr.kind != ReprKind::C {
        let tag_size = definition.tag_type().byte_size();
        let Some(variants) = variant_fields(&variant_definitions, tag_size, &repr, context)? else {
            return Ok(None);
        };
        Some(variants)
    } else {
        None
    };

    let variants_requiring_tag = (0..variants.len())
        .filter(|&index| !variants[index].is_uninhabited_and_zero_sized())
        .collect_vec();
    if !fixed_layout && variants_requiring_tag.len() <= 1 {
        return Ok(Some(tagless_enum_layout(
            &variant_definitions,
            &variants,
            variants_requiring_tag.first().copied().unwrap_or(0),
            &repr,
        )?));
    }

    let tagged = tagged_enum_layout(
        definition,
        &variant_definitions,
        variants_after_tag.as_deref().unwrap_or(&variants),
        variants_after_tag.is_some(),
        &repr,
    )?;
    if fixed_layout {
        return Ok(Some(tagged));
    }
    let Some(niche_filled) = niche_filled_enum_layout(&variant_definitions, &variants, &repr)?
    else {
        return Ok(Some(tagged));
    };
    Ok(Some(
        match (
            tagged.size.cmp(&niche_filled.size),
            tagged
                .available_niche()
                .cmp(&niche_filled.available_niche()),
        ) {
            (Ordering::Greater, _) | (Ordering::Equal, Ordering::Less) => niche_filled,
            _ => tagged,
        },
    ))
}

/// The layout of an enum that can only ever hold one variant (`held`):
/// it contains that variant's fields and nothing else, like a struct.
/// Also the layout of an enum with no variants, which has no values.
fn tagless_enum_layout(
    variant_definitions: &[EnumVariantDefinition],
    variants: &[VariantFields],
    held: usize,
    repr: &Repr,
) -> Result<EnumLayoutDraft> {
    let (alignment, size, niche, is_uninhabited) = match variants.get(held) {
        Some(variant) => {
            let alignment = raised_alignment(variant.alignment, repr);
            (
                alignment,
                align_up(variant.size, alignment)?,
                variant.niche,
                variant.is_uninhabited,
            )
        }
        None => (raised_alignment(1, repr), 0, None, true),
    };
    Ok(EnumLayoutDraft {
        enum_: EnumMemoryLayout {
            tag: EnumTag::None {
                variant_index: held,
            },
            variants: variant_definitions
                .iter()
                .zip(variants)
                .map(|(definition, variant)| VariantMemoryLayout {
                    variant: definition.clone(),
                    tag: None,
                    fields: variant.fields.clone(),
                })
                .collect(),
        },
        size,
        alignment,
        niche,
        is_uninhabited,
    })
}

/// Create the most common kind of enum layout: a tag at offset 0 and every variant's fields after it.
///
/// Every variant's payload starts at the same offset, so the gap after the tag has to
/// satisfy the widest field alignment in the whole enum rather than in any one variant --
/// unless `fields_follow_tag`, in which case `variants` were laid out past the tag already.
/// The tag's own unused values are the niche left for an enclosing enum.
fn tagged_enum_layout(
    definition: &EnumDefinition,
    variant_definitions: &[EnumVariantDefinition],
    variants: &[VariantFields],
    fields_follow_tag: bool,
    repr: &Repr,
) -> Result<EnumLayoutDraft> {
    // Only a `repr(C)` enum with a single variant gets here without needing a tag.
    let tag_type = (repr.integer.is_some() || variants.len() > 1).then(|| definition.tag_type());
    let tag_size = tag_type.map_or(0, |type_| type_.byte_size());
    let tag_alignment = tag_type.map_or(1, |type_| type_.alignment());
    let payload_alignment = variants
        .iter()
        .map(|variant| variant.alignment)
        .max()
        .unwrap_or(1);
    let payload_offset = if fields_follow_tag {
        0
    } else {
        align_up(tag_size, payload_alignment)?
    };

    let mut layouts = Vec::new();
    let mut discriminants = None::<(i128, i128)>;
    for (definition, variant) in variant_definitions.iter().zip(variants) {
        let tag = tag_type
            .map(|type_| definition.discriminant().to_bytes_as(type_))
            .transpose()?;
        // `rustc` leaves a variant that cannot be constructed out of the tag's valid range,
        // which leaves more of the range for a niche -- except in `repr(C)`, whose tag has
        // to be able to hold any discriminant the C side could hand over.
        if let (Some(tag), Some(type_)) = (&tag, tag_type)
            && (repr.kind == ReprKind::C || !variant.is_uninhabited)
        {
            let value = scalar_from_bytes(tag, type_.is_signed());
            discriminants = Some(match discriminants {
                Some((low, high)) => (low.min(value), high.max(value)),
                None => (value, value),
            });
        }
        layouts.push(VariantMemoryLayout {
            variant: definition.clone(),
            tag,
            fields: variant.shifted_fields(payload_offset),
        });
    }
    let alignment = raised_alignment(max(tag_alignment, payload_alignment), repr);
    let max_payload_size = variants
        .iter()
        .map(|variant| variant.size)
        .max()
        .unwrap_or(if fields_follow_tag { tag_size } else { 0 });
    let niche = tag_type.and_then(|_| {
        let (low, high) = discriminants.unwrap_or((0, 0));
        let mask = max_scalar_value(tag_size);
        Niche::new(
            0,
            tag_size,
            WrappingRange {
                start: low as u128 & mask,
                end: high as u128 & mask,
            },
        )
    });
    Ok(EnumLayoutDraft {
        enum_: EnumMemoryLayout {
            tag: match tag_type {
                Some(_) => EnumTag::Direct {
                    byte_range: 0..tag_size,
                },
                None => EnumTag::None { variant_index: 0 },
            },
            variants: layouts,
        },
        size: align_up(payload_offset + max_payload_size, alignment)?,
        alignment,
        niche,
        is_uninhabited: variants.iter().all(|variant| variant.is_uninhabited),
    })
}

/// The largest variant stored as is, and every other one marked by a value its niche
/// cannot otherwise hold -- `None` in `Option<&T>` is the null address.
///
/// `None` when the niche is too small to give every other variant a value, or when some
/// other variant's fields cannot be kept clear of it.
fn niche_filled_enum_layout(
    variant_definitions: &[EnumVariantDefinition],
    variants: &[VariantFields],
    repr: &Repr,
) -> Result<Option<EnumLayoutDraft>> {
    // The last of the largest on a tie, as `rustc`'s `max_by_key` picks it.
    let Some(untagged) = (0..variants.len()).max_by_key(|&index| variants[index].size) else {
        return Ok(None);
    };
    let needs_tag =
        |index: usize| index != untagged && !variants[index].is_uninhabited_and_zero_sized();
    let (Some(first), Some(last)) = (
        (0..variants.len()).find(|&index| needs_tag(index)),
        (0..variants.len()).rev().find(|&index| needs_tag(index)),
    ) else {
        return Ok(None);
    };
    let Some(niche) = variants[untagged].niche else {
        return Ok(None);
    };
    let Some((niche_start, reserved)) = niche.reserve((last - first + 1) as u128) else {
        return Ok(None);
    };
    let alignment = raised_alignment(
        variants
            .iter()
            .map(|variant| variant.alignment)
            .max()
            .unwrap_or(1),
        repr,
    );
    let size = align_up(variants[untagged].size, alignment)?;

    let mut layouts = Vec::new();
    for (index, (definition, variant)) in variant_definitions.iter().zip(variants).enumerate() {
        // Every other variant goes either wholly before the niche or wholly after it.
        let offset = if index == untagged || variant.size <= niche.offset {
            0
        } else {
            let offset = align_up(niche.offset + niche.size, variant.alignment)?;
            if offset + variant.size > size {
                return Ok(None);
            }
            offset
        };
        let tag = (index != untagged && (first..=last).contains(&index)).then(|| {
            let value = niche_start.wrapping_add((index - first) as u128);
            niche.bytes_of(value & max_scalar_value(niche.size))
        });
        layouts.push(VariantMemoryLayout {
            variant: definition.clone(),
            tag,
            fields: variant.shifted_fields(offset),
        });
    }
    Ok(Some(EnumLayoutDraft {
        enum_: EnumMemoryLayout {
            tag: EnumTag::Niche {
                byte_range: niche.offset..niche.offset + niche.size,
                untagged_variant_index: untagged,
            },
            variants: layouts,
        },
        size,
        alignment,
        niche: Niche::new(reserved.offset, reserved.size, reserved.valid_range),
        is_uninhabited: variants.iter().all(|variant| variant.is_uninhabited),
    }))
}
