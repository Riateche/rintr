#![allow(dead_code)]

use {
    crate::{
        Context, Error, ErrorId, ErrorLevel, Result, bail,
        definitions::{EnumVariantDefinition, Knowns, MethodDefinition},
        execution::find_drop_impl_fn,
        packages::Definitions,
        type_::{NumericType, Type, pointer_byte_size},
    },
    serde::{Deserialize, Serialize},
    std::{cmp::max, ops::Range, sync::Arc},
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

/// Every field starts at offset 0 and the whole is as wide as the widest of them.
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
                Ok(Some(MemoryLayout {
                    size: Some(item_size * length),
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
                let Some((field_layouts, size)) =
                    fields_layout(type_.fields().iter().map(|f| (None, f)), false, 0, context)?
                else {
                    return Ok(None);
                };
                Ok(Some(MemoryLayout {
                    size,
                    alignment: 1,
                    is_copy: field_layouts.iter().all(|item| item.layout.is_copy),
                    needs_drop: field_layouts.iter().any(|item| item.layout.needs_drop),
                    drop_impl_method: None,
                    kind: MemoryLayoutKind::StructOrTuple(StructOrTupleMemoryLayout {
                        fields: field_layouts,
                    }),
                }))
            }
            Type::Enum(enum_type) => {
                let definition =
                    enum_type.enum_definition(context, &Knowns::EMPTY, ErrorLevel::Detailed)?;
                let discriminant_byte_size = if definition.repr_discriminant_type().is_some()
                    || definition.variants().len() > 1
                {
                    Some(definition.tag_type().byte_size())
                } else {
                    None
                };
                let variants_offset = discriminant_byte_size.unwrap_or(0);
                let mut variants = Vec::new();
                let mut max_variant_size = 0;
                for variant in definition.variants() {
                    let Some((field_layouts, variant_size)) = fields_layout(
                        variant.fields().fields().map(|f| (f.ident(), f.type_())),
                        true,
                        discriminant_byte_size.unwrap_or(0),
                        context,
                    )?
                    else {
                        return Ok(None);
                    };
                    let variant_size =
                        variant_size.context(ErrorLevel::Detailed, "enums are always sized")?;
                    variants.push(VariantMemoryLayout {
                        variant: variant.clone(),
                        byte_range: variants_offset..variants_offset + variant_size,
                        discriminant: variant.discriminant().to_bytes_as(definition.tag_type())?,
                        fields: field_layouts,
                    });
                    max_variant_size = max(max_variant_size, variant_size);
                }
                let drop_impl_method =
                    find_drop_impl_fn(context, type_, &Knowns::EMPTY, ErrorLevel::Detailed)?;
                let size = discriminant_byte_size.unwrap_or(0) + max_variant_size;
                Ok(Some(MemoryLayout {
                    size: Some(size),
                    alignment: 1,
                    // Nominal, so `Copy` is whatever the impl says -- unlike a tuple or an
                    // array, all-`Copy` fields do not make a struct or enum `Copy`.
                    is_copy: context.is_copy(type_, &Knowns::EMPTY),
                    needs_drop: drop_impl_method.is_some()
                        || variants.iter().any(|variant| {
                            variant.fields.iter().any(|item| item.layout.needs_drop)
                        }),
                    drop_impl_method,
                    kind: MemoryLayoutKind::Enum(EnumMemoryLayout {
                        discriminant_byte_range: discriminant_byte_size.map(|size| 0..size),
                        variants,
                    }),
                }))
            }
            Type::Struct(struct_type) => {
                let definition =
                    struct_type.struct_definition(context, &Knowns::EMPTY, ErrorLevel::Detailed)?;
                let Some((field_layouts, size)) = fields_layout(
                    definition.fields().fields().map(|f| (f.ident(), f.type_())),
                    false,
                    0,
                    context,
                )?
                else {
                    return Ok(None);
                };
                let drop_impl_method =
                    find_drop_impl_fn(context, type_, &Knowns::EMPTY, ErrorLevel::Detailed)?;

                Ok(Some(MemoryLayout {
                    size,
                    alignment: 1,
                    // Same as enum: nominal types take `Copy` from the impl.
                    is_copy: context.is_copy(type_, &Knowns::EMPTY),
                    needs_drop: drop_impl_method.is_some()
                        || field_layouts.iter().any(|item| item.layout.needs_drop),
                    drop_impl_method,
                    kind: MemoryLayoutKind::StructOrTuple(StructOrTupleMemoryLayout {
                        fields: field_layouts,
                    }),
                }))
            }
            Type::Union(union_type) => {
                let definition =
                    union_type.union_definition(context, &Knowns::EMPTY, ErrorLevel::Detailed)?;
                let mut field_layouts = Vec::new();
                let mut size = 0;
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
                    field_layouts.push(FieldMemoryLayout {
                        name: field.ident().cloned(),
                        offset: 0,
                        type_: field.type_().clone(),
                        layout,
                    });
                }
                let drop_impl_method =
                    find_drop_impl_fn(context, type_, &Knowns::EMPTY, ErrorLevel::Detailed)?;

                Ok(Some(MemoryLayout {
                    size: Some(size),
                    alignment: 1,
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

fn fields_layout<'a>(
    fields: impl IntoIterator<Item = (Option<&'a Ident>, &'a Type)>,
    is_enum: bool,
    initial_offset: usize,
    context: Definitions<'_>,
) -> Result<Option<(Vec<FieldMemoryLayout>, Option<usize>)>> {
    let mut fields = fields.into_iter().peekable();
    let mut offset = initial_offset;
    let mut size = Some(0);
    let mut field_layouts = Vec::new();
    while let Some((field_name, field_type)) = fields.next() {
        let Some(item_layout) = field_type.try_memory_layout(context)? else {
            return Ok(None);
        };
        let field_size = item_layout.size;
        field_layouts.push(FieldMemoryLayout {
            name: field_name.cloned(),
            offset,
            type_: field_type.clone(),
            layout: item_layout,
        });
        if let Some(field_size) = field_size {
            offset += field_size;
            size = size.map(|s| s + field_size);
        } else if fields.peek().is_none() && !is_enum {
            // Last field is allowed to be unsized.
            // No need to update `offset` - it's the last iteration,
            // so it won't be used anymore.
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
    Ok(Some((field_layouts, size)))
}
