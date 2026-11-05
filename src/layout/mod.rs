//! How values of each type are laid out in memory.

mod array;
mod enum_;
mod fields;
mod niche;
mod struct_;
mod union_;

pub use self::{
    array::ArrayMemoryLayout,
    enum_::EnumMemoryLayout,
    niche::{Niche, WrappingRange},
    struct_::StructOrTupleMemoryLayout,
    union_::UnionMemoryLayout,
};

use {
    self::niche::non_null_niche,
    crate::{
        Context, Error, ErrorId, ErrorLevel, Result, bail,
        definitions::{MethodDefinition, Repr, ReprKind},
        ensure,
        error::unsupported_spanless,
        packages::Definitions,
        type_::{NumericType, Type, pointer_byte_size},
    },
    serde::{Deserialize, Serialize},
    std::{
        cmp::{max, min},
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
    /// The scalar in this type with the most invalid bit patterns.
    /// An enclosing enum can use to store its tag inside the niche for free.
    /// Chosen the way `rustc` chooses its `largest_niche`, so
    /// that the enums built around it come out the same size
    /// (which is required for transmutes to work).
    pub niche: Option<Niche>,
    /// No value of this type can exist, e.g. `!`, an enum with no variants, or anything that
    /// contains another uninhabited value.
    pub is_uninhabited: bool,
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
pub struct FieldMemoryLayout {
    pub name: Option<Ident>,
    pub offset: usize,
    pub type_: Type,
    #[serde(with = "serde_rc")]
    pub layout: Arc<MemoryLayout>,
}

impl MemoryLayout {
    /// A sized, inhabited leaf with nothing to drop and no fields to look into.
    fn scalar(size: usize, alignment: usize, is_copy: bool, niche: Option<Niche>) -> Self {
        MemoryLayout {
            size: Some(size),
            alignment,
            is_copy,
            needs_drop: false,
            drop_impl_method: None,
            niche,
            is_uninhabited: false,
            kind: MemoryLayoutKind::Single,
        }
    }

    pub fn compute(type_: &Type, context: Definitions<'_>) -> Result<Option<MemoryLayout>> {
        match type_ {
            Type::Numeric(type_) => {
                let layout = match type_ {
                    NumericType::Bool => MemoryLayout::scalar(
                        size_of::<bool>(),
                        align_of::<bool>(),
                        true,
                        Niche::new(0, size_of::<bool>(), WrappingRange { start: 0, end: 1 }),
                    ),
                    NumericType::Char => MemoryLayout::scalar(
                        size_of::<char>(),
                        align_of::<char>(),
                        true,
                        Niche::new(
                            0,
                            size_of::<char>(),
                            WrappingRange {
                                start: 0,
                                end: char::MAX.into(),
                            },
                        ),
                    ),
                    NumericType::Integer(type_) => {
                        MemoryLayout::scalar(type_.byte_size(), type_.alignment(), true, None)
                    }
                    NumericType::Float(type_) => {
                        MemoryLayout::scalar(type_.byte_size(), type_.alignment(), true, None)
                    }
                    // These types should not appear during execution.
                    NumericType::UnknownInteger(_) => {
                        bail!(ErrorLevel::Detailed, "unknown integer type")
                    }
                    NumericType::UnknownFloat(_) => {
                        bail!(ErrorLevel::Detailed, "unknown float type")
                    }
                };
                Ok(Some(layout))
            }
            Type::Str => Ok(Some(MemoryLayout {
                size: None,
                alignment: 1,
                is_copy: true,
                needs_drop: false,
                drop_impl_method: None,
                niche: None,
                is_uninhabited: false,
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
                niche: None,
                is_uninhabited: false,
                kind: MemoryLayoutKind::Single,
            })),
            Type::Never => Ok(Some(MemoryLayout {
                is_uninhabited: true,
                ..MemoryLayout::scalar(0, 1, true, None)
            })),
            Type::Slice(type_) => array::slice_layout(type_, context),
            Type::Array(type_) => array::array_layout(type_, context),
            Type::Tuple(type_) => struct_::tuple_layout(type_, context),
            Type::Enum(enum_type) => enum_::enum_memory_layout(type_, enum_type, context),
            Type::Struct(struct_type) => struct_::struct_layout(type_, struct_type, context),
            Type::Union(union_type) => union_::union_layout(type_, union_type, context),
            // Never null, whatever it points at.
            Type::Fn(_) => Ok(Some(MemoryLayout::scalar(
                size_of::<usize>(),
                align_of::<usize>(),
                true,
                Some(non_null_niche()),
            ))),
            Type::Ref(type_) => Ok(Some(MemoryLayout::scalar(
                pointer_byte_size(type_.target()),
                // A wide pointer is two words wide but still only word-aligned, so the
                // alignment does not follow the size here.
                align_of::<usize>(),
                // `&T` is `Copy`; `&mut T` is not `Copy`.
                !type_.is_mutable(),
                // A reference is never null, and the niche is in the first word
                // (data pointer), whether or not metadata follows.
                Some(non_null_niche()),
            ))),
            Type::Pointer(type_) => Ok(Some(MemoryLayout::scalar(
                pointer_byte_size(type_.target()),
                align_of::<usize>(),
                true,
                None,
            ))),
            // A closure reaches here only in the form its capture struct takes: desugaring
            // retires `Type::Closure` into `Type::Struct` before anything asks for a layout,
            // and the struct is laid out like any other.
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
