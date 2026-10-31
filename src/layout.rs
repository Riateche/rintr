use {
    crate::{
        Context, Error, ErrorId, ErrorLevel, Result, bail,
        definitions::{EnumVariantDefinition, Knowns, MethodDefinition, Repr, ReprKind},
        ensure,
        error::unsupported_spanless,
        execution::find_drop_impl_fn,
        packages::Definitions,
        type_::{NumericType, Type, pointer_byte_size},
    },
    serde::{Deserialize, Serialize},
    std::{
        cmp::{max, min},
        ops::Range,
        sync::Arc,
    },
    syn::Ident,
};

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct MemoryLayout {
    /// Not present for unsized types ([T], str)
    pub size: Option<usize>,
    pub alignment: usize,
    pub is_copy: bool,
    // This type or any type within it has a drop impl.
    pub needs_drop: bool,
    // `impl Drop` on this type.
    pub drop_impl_method: Option<MethodDefinition>,
    pub kind: MemoryLayoutKind,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum MemoryLayoutKind {
    StructOrTuple(StructOrTupleMemoryLayout),
    Array(ArrayMemoryLayout),
    Enum(EnumMemoryLayout),
    Union(UnionMemoryLayout),
    Single,
}

impl MemoryLayoutKind {
    pub fn as_struct_or_tuple(&self) -> Option<&StructOrTupleMemoryLayout> {
        if let Self::StructOrTuple(v) = self {
            Some(v)
        } else {
            None
        }
    }

    pub fn as_array(&self) -> Option<&ArrayMemoryLayout> {
        if let Self::Array(v) = self {
            Some(v)
        } else {
            None
        }
    }

    pub fn as_enum(&self) -> Option<&EnumMemoryLayout> {
        if let Self::Enum(v) = self {
            Some(v)
        } else {
            None
        }
    }

    pub fn as_union(&self) -> Option<&UnionMemoryLayout> {
        if let Self::Union(v) = self {
            Some(v)
        } else {
            None
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct StructOrTupleMemoryLayout {
    pub fields: Vec<FieldMemoryLayout>,
}

/// Every field starts at offset 0 and the whole is as wide as the widest of them, rounded up
/// to the union's own alignment.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct UnionMemoryLayout {
    pub fields: Vec<FieldMemoryLayout>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct FieldMemoryLayout {
    pub name: Option<Ident>,
    pub offset: usize,
    pub type_: Type,
    #[serde(with = "serde_rc")]
    pub layout: Arc<MemoryLayout>,
}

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

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct EnumMemoryLayout {
    pub discriminant_byte_range: Option<Range<usize>>,
    pub variants: Vec<VariantMemoryLayout>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct VariantMemoryLayout {
    pub variant: EnumVariantDefinition,
    // range of fields data in the enum data
    pub byte_range: Range<usize>,
    pub discriminant: Vec<u8>,
    pub fields: Vec<FieldMemoryLayout>,
}

impl MemoryLayout {
    pub fn compute(type_: &Type, context: Definitions<'_>) -> Result<Option<MemoryLayout>> {
        match type_ {
            Type::Numeric(type_) => {
                let (size, alignment) = match type_ {
                    NumericType::Bool => (size_of::<bool>(), align_of::<bool>()),
                    NumericType::Char => (size_of::<char>(), align_of::<char>()),
                    NumericType::Integer(type_) => (type_.byte_size(), type_.alignment()),
                    NumericType::Float(type_) => (type_.byte_size(), type_.alignment()),
                    // These types should not appear during execution.
                    NumericType::UnknownInteger(_) => {
                        bail!(ErrorLevel::Detailed, "unknown integer type")
                    }
                    NumericType::UnknownFloat(_) => {
                        bail!(ErrorLevel::Detailed, "unknown float type")
                    }
                };
                Ok(Some(MemoryLayout {
                    size: Some(size),
                    alignment,
                    is_copy: true,
                    needs_drop: false,
                    drop_impl_method: None,
                    kind: MemoryLayoutKind::Single,
                }))
            }
            Type::Str => Ok(Some(MemoryLayout {
                size: None,
                alignment: 1,
                is_copy: true,
                needs_drop: false,
                drop_impl_method: None,
                kind: MemoryLayoutKind::Single,
            })),
            // The real size and alignment of what a trait object points at travel in its
            // vtable; nothing asks a layout for them, because an unsized type has none.
            // `needs_drop` is pessimistic for the same reason: which `Drop` runs is decided
            // by the vtable, not here.
            Type::Dyn(_) => Ok(Some(MemoryLayout {
                size: None,
                alignment: 1,
                is_copy: false,
                needs_drop: true,
                drop_impl_method: None,
                kind: MemoryLayoutKind::Single,
            })),
            Type::Never => Ok(Some(MemoryLayout {
                size: Some(0),
                alignment: 1,
                is_copy: true,
                needs_drop: false,
                drop_impl_method: None,
                kind: MemoryLayoutKind::Single,
            })),
            Type::Slice(type_) => {
                let Some(item_layout) = type_.item().try_memory_layout(context)? else {
                    return Ok(None);
                };
                Ok(Some(MemoryLayout {
                    size: None,
                    alignment: item_layout.alignment,
                    is_copy: item_layout.is_copy,
                    needs_drop: item_layout.needs_drop,
                    drop_impl_method: None,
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
            Type::Array(type_) => {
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
                    kind: MemoryLayoutKind::Array(ArrayMemoryLayout {
                        len: Some(length),
                        stride: item_size,
                        item_type: type_.item().clone(),
                        item_layout,
                    }),
                }))
            }
            Type::Tuple(type_) => {
                // A tuple cannot have `repr` attributes, so it is laid out like a
                // `repr(Rust)` struct -- which here currently is the same as `repr(C)`.
                let Some(fields) = fields_layout(
                    type_.fields().iter().map(|f| (None, f)),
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
                    kind: MemoryLayoutKind::StructOrTuple(StructOrTupleMemoryLayout {
                        fields: fields.fields,
                    }),
                }))
            }
            Type::Enum(enum_type) => {
                let definition =
                    enum_type.enum_definition(context, &Knowns::EMPTY, ErrorLevel::Detailed)?;
                let repr = definition.repr();
                ensure_layout_is_supported(&repr)?;
                let tag_type = (repr.integer.is_some() || definition.variants().len() > 1)
                    .then(|| definition.tag_type());
                let tag_size = tag_type.map_or(0, |type_| type_.byte_size());
                let tag_alignment = tag_type.map_or(1, |type_| type_.alignment());

                // Every variant's payload starts at the same offset, so the gap after the tag
                // has to satisfy the widest field alignment in the whole enum rather than in
                // any one variant.
                let variant_definitions = definition.variants();
                let Some(payload_alignment) =
                    max_field_alignment(&variant_definitions, repr.packed, context)?
                else {
                    return Ok(None);
                };
                let payload_offset = align_up(tag_size, payload_alignment)?;

                let mut variants = Vec::new();
                let mut max_payload_size = 0;
                for variant in variant_definitions {
                    let Some(fields) = fields_layout(
                        variant.fields().fields().map(|f| (f.ident(), f.type_())),
                        true,
                        payload_offset,
                        repr.packed,
                        context,
                    )?
                    else {
                        return Ok(None);
                    };
                    let payload_size = fields
                        .size
                        .context(ErrorLevel::Detailed, "enums are always sized")?;
                    variants.push(VariantMemoryLayout {
                        variant: variant.clone(),
                        byte_range: payload_offset..payload_offset + payload_size,
                        discriminant: variant.discriminant().to_bytes_as(definition.tag_type())?,
                        fields: fields.fields,
                    });
                    max_payload_size = max(max_payload_size, payload_size);
                }
                let drop_impl_method =
                    find_drop_impl_fn(context, type_, &Knowns::EMPTY, ErrorLevel::Detailed)?;
                let alignment = raised_alignment(max(tag_alignment, payload_alignment), &repr);
                Ok(Some(MemoryLayout {
                    size: Some(align_up(payload_offset + max_payload_size, alignment)?),
                    alignment,
                    // Nominal, so `Copy` is whatever the impl says -- unlike a tuple or an
                    // array, all-`Copy` fields do not make a struct or enum `Copy`.
                    is_copy: context.is_copy(type_, &Knowns::EMPTY),
                    needs_drop: drop_impl_method.is_some()
                        || variants.iter().any(|variant| {
                            variant.fields.iter().any(|item| item.layout.needs_drop)
                        }),
                    drop_impl_method,
                    kind: MemoryLayoutKind::Enum(EnumMemoryLayout {
                        discriminant_byte_range: tag_type.map(|type_| 0..type_.byte_size()),
                        variants,
                    }),
                }))
            }
            Type::Struct(struct_type) => {
                let definition =
                    struct_type.struct_definition(context, &Knowns::EMPTY, ErrorLevel::Detailed)?;
                let repr = definition.repr();
                ensure_layout_is_supported(&repr)?;
                let Some(fields) = fields_layout(
                    definition.fields().fields().map(|f| (f.ident(), f.type_())),
                    false,
                    0,
                    repr.packed,
                    context,
                )?
                else {
                    return Ok(None);
                };
                let drop_impl_method =
                    find_drop_impl_fn(context, type_, &Knowns::EMPTY, ErrorLevel::Detailed)?;
                let alignment = raised_alignment(fields.alignment, &repr);

                Ok(Some(MemoryLayout {
                    size: fields.padded_size(alignment)?,
                    alignment,
                    // Same as enum: nominal types take `Copy` from the impl.
                    is_copy: context.is_copy(type_, &Knowns::EMPTY),
                    needs_drop: drop_impl_method.is_some()
                        || fields.fields.iter().any(|item| item.layout.needs_drop),
                    drop_impl_method,
                    kind: MemoryLayoutKind::StructOrTuple(StructOrTupleMemoryLayout {
                        fields: fields.fields,
                    }),
                }))
            }
            Type::Union(union_type) => {
                let definition =
                    union_type.union_definition(context, &Knowns::EMPTY, ErrorLevel::Detailed)?;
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
                let drop_impl_method =
                    find_drop_impl_fn(context, type_, &Knowns::EMPTY, ErrorLevel::Detailed)?;
                let alignment = raised_alignment(alignment, &repr);

                Ok(Some(MemoryLayout {
                    size: Some(align_up(size, alignment)?),
                    alignment,
                    // Same as a struct or enum: nominal, so `Copy` is whatever the impl says.
                    is_copy: context.is_copy(type_, &Knowns::EMPTY),
                    // Deliberately not derived from the fields, unlike every other kind here:
                    // nothing knows which field is live, so a union's fields are never
                    // dropped automatically and only its own `Drop` impl can be called.
                    needs_drop: drop_impl_method.is_some(),
                    drop_impl_method,
                    kind: MemoryLayoutKind::Union(UnionMemoryLayout {
                        fields: field_layouts,
                    }),
                }))
            }
            Type::Fn(_) => Ok(Some(MemoryLayout {
                size: Some(size_of::<usize>()),
                alignment: align_of::<usize>(),
                is_copy: true,
                needs_drop: false,
                drop_impl_method: None,
                kind: MemoryLayoutKind::Single,
            })),
            // A wide pointer is two words wide but still only word-aligned, so the
            // alignment does not follow the size here.
            Type::Ref(type_) => Ok(Some(MemoryLayout {
                size: Some(pointer_byte_size(type_.target())),
                alignment: align_of::<usize>(),
                // `&T` is `Copy`; `&mut T` is not `Copy`.
                is_copy: !type_.is_mutable(),
                needs_drop: false,
                drop_impl_method: None,
                kind: MemoryLayoutKind::Single,
            })),
            Type::Pointer(type_) => Ok(Some(MemoryLayout {
                size: Some(pointer_byte_size(type_.target())),
                alignment: align_of::<usize>(),
                is_copy: true,
                needs_drop: false,
                drop_impl_method: None,
                kind: MemoryLayoutKind::Single,
            })),
            // A closure reaches here only in the form its capture struct takes: desugaring
            // retires `Type::Closure` into `Type::Struct` before anything asks for a layout,
            // and the struct is laid out like any other above.
            Type::Closure(type_) => bail!(Error::new_spanless(
                ErrorId::Internal,
                format!("{type_} was not desugared before its layout was needed"),
                ErrorLevel::Detailed,
            )),
            Type::Parameter(_) | Type::Infer | Type::Unknown(_) | Type::AssociatedType(_) => {
                Ok(None)
            }
        }
    }
}

/// Where a composite's fields sit, before the composite rounds itself up.
struct FieldsLayout {
    fields: Vec<FieldMemoryLayout>,
    /// How far the fields reach past `initial_offset`, with no trailing padding: only the
    /// caller knows whether `repr(align)` raises the alignment that decides it. `None` if the
    /// last field is unsized.
    size: Option<usize>,
    /// The widest field alignment, already clamped by `packed`. At least 1.
    alignment: usize,
}

impl FieldsLayout {
    /// [`Self::size`] rounded up to `alignment`, which is what the composite's size is.
    fn padded_size(&self, alignment: usize) -> Result<Option<usize>> {
        self.size.map(|size| align_up(size, alignment)).transpose()
    }
}

/// Lay fields out in declaration order, each on its own alignment.
///
/// This is `repr(C)`, used for `repr(Rust)` too: the default layout is unspecified, so one
/// implementation covers both. Fields are never reordered, so a size here can exceed what
/// `rustc` would give the same `repr(Rust)` type.
fn fields_layout<'a>(
    fields: impl IntoIterator<Item = (Option<&'a Ident>, &'a Type)>,
    is_enum: bool,
    initial_offset: usize,
    packed: Option<usize>,
    context: Definitions<'_>,
) -> Result<Option<FieldsLayout>> {
    let mut fields = fields.into_iter().peekable();
    let mut offset = initial_offset;
    let mut size = Some(0);
    let mut alignment = 1;
    let mut field_layouts = Vec::new();
    while let Some((field_name, field_type)) = fields.next() {
        let Some(item_layout) = field_type.try_memory_layout(context)? else {
            return Ok(None);
        };
        let field_size = item_layout.size;
        // Before the sized/unsized split: an unsized last field still has an offset to be
        // padded to, and an alignment the composite has to honour.
        let field_alignment = clamped_alignment(&item_layout, packed);
        alignment = max(alignment, field_alignment);
        offset = align_up(offset, field_alignment)?;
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
    }))
}

/// The widest alignment any variant's field needs, which is where an enum's payload starts.
///
/// `None` when a field type is not concrete yet, as [`fields_layout`] reports it.
fn max_field_alignment(
    variants: &[EnumVariantDefinition],
    packed: Option<usize>,
    context: Definitions<'_>,
) -> Result<Option<usize>> {
    let mut alignment = 1;
    for variant in variants {
        for field in variant.fields().fields() {
            let Some(layout) = field.type_().try_memory_layout(context)? else {
                return Ok(None);
            };
            alignment = max(alignment, clamped_alignment(&layout, packed));
        }
    }
    Ok(Some(alignment))
}

/// A field's alignment as `packed` leaves it: `repr(packed(N))` caps every field at `N`.
fn clamped_alignment(layout: &MemoryLayout, packed: Option<usize>) -> usize {
    match packed {
        Some(packed) => min(layout.alignment, packed),
        None => layout.alignment,
    }
}

/// `repr(align(N))` only ever raises an alignment, never lowers it.
fn raised_alignment(alignment: usize, repr: &Repr) -> usize {
    max(alignment, repr.align.unwrap_or(1))
}

fn align_up(offset: usize, alignment: usize) -> Result<usize> {
    offset
        .checked_next_multiple_of(alignment)
        .context(ErrorLevel::Detailed, "memory layout size overflow")
}

/// `#[repr(simd)]` lays a type out as a vector register, which nothing here models.
///
/// Rejected when a layout is asked for rather than when the type is defined, so that the
/// `repr(simd)` types in `core` keep loading as long as nothing lays one out.
fn ensure_layout_is_supported(repr: &Repr) -> Result<()> {
    ensure!(
        repr.kind != ReprKind::Simd,
        unsupported_spanless("`#[repr(simd)]` type", ErrorLevel::Detailed)
    );
    Ok(())
}
