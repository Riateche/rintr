use {
    crate::{
        bail,
        error::{Context, Error, ErrorId, ErrorLevel, Result, WithErrSpan},
        execution::MemoryRef,
        type_::{IntegerType, IntegerValue, Type},
    },
    syn::spanned::Spanned,
};

/// Cast `source` to `destination_type`.
pub fn cast_value(
    source: &MemoryRef,
    source_type: &Type,
    output_memory: &MemoryRef,
    destination_type: &Type,
    span: &impl Spanned,
    error_level: ErrorLevel,
) -> Result<MemoryRef> {
    if let Some(output) = cast_unsize(
        source,
        source_type,
        output_memory,
        destination_type,
        error_level,
    )
    .or_err_span(span)?
    {
        return Ok(output);
    }

    // `*[const|mut] T as *[const|mut] U`
    if source_type.is_pointer() && destination_type.is_pointer() {
        output_memory.set_from(source)?;
        return Ok(output_memory.clone());
    }

    // `&T as *const T`: same representation, wide or thin.
    if matches!(source_type, Type::Ref(_))
        && let Some(destination) = destination_type.pointee()
        && source_type.pointee() == Some(destination)
    {
        output_memory.set_from(source)?;
        return Ok(output_memory.clone());
    }

    if let Some(source_value) = CastSourceValue::load(source, source_type)? {
        if let Some(destination_int_type) =
            destination_type.as_numeric().and_then(|t| t.as_integer())
        {
            return source_value.cast_to(*destination_int_type, output_memory);
        }
    }

    bail!(Error::new(
        ErrorId::InvalidCast,
        span,
        format!(
            "unable to cast from {} to {}",
            source_type.description_for_error(),
            destination_type.description_for_error()
        ),
        "an `as` expression can only be used to convert between primitive types or to coerce to a specific trait object",
        error_level
    ));
}

/// `&[T; N] as &[T]`, and the same for `&mut`, `*const` and `*mut`.
///
/// Returns `None` when source and destination types are not eligible for this kind of cast.
///
/// Nothing behind the pointer is converted: the address is copied as it stands, and the
/// array's length becomes the pointer's.
fn cast_unsize(
    source: &MemoryRef,
    source_type: &Type,
    output_memory: &MemoryRef,
    destination_type: &Type,
    error_level: ErrorLevel,
) -> Result<Option<MemoryRef>> {
    let (Some(Type::Array(array)), Some(Type::Slice(slice))) =
        (source_type.pointee(), destination_type.pointee())
    else {
        return Ok(None);
    };
    if array.item() != slice.item() {
        return Ok(None);
    }
    if source_type.is_pointer() && destination_type.is_ref() {
        return Ok(None);
    }
    let source_is_mut = source_type.is_ref_mut() || source_type.is_ptr_mut();
    let destination_is_mut = destination_type.is_ref_mut() || destination_type.is_ptr_mut();
    if !source_is_mut && destination_is_mut {
        return Ok(None);
    }

    let count = array
        .length_value()
        .context(error_level, "array length is not a concrete value")?;
    let word = size_of::<usize>();
    let addr = source.slice(..word)?.load_value::<usize>()?;
    output_memory.slice(..word)?.store_value(&addr)?;
    output_memory.slice(word..2 * word)?.store_value(&count)?;
    Ok(Some(output_memory.clone()))
}

type CastSourceValue = IntegerValue;

impl CastSourceValue {
    fn load(source: &MemoryRef, source_type: &Type) -> Result<Option<Self>> {
        let Some(type_) = source_type.as_numeric().and_then(|t| t.as_integer()) else {
            // Only integers are supported for now.
            return Ok(None);
        };

        let value = match type_ {
            IntegerType::I8 => Self::I8(source.load_value()?),
            IntegerType::I16 => Self::I16(source.load_value()?),
            IntegerType::I32 => Self::I32(source.load_value()?),
            IntegerType::I64 => Self::I64(source.load_value()?),
            IntegerType::I128 => Self::I128(source.load_value()?),
            IntegerType::U8 => Self::U8(source.load_value()?),
            IntegerType::U16 => Self::U16(source.load_value()?),
            IntegerType::U32 => Self::U32(source.load_value()?),
            IntegerType::U64 => Self::U64(source.load_value()?),
            IntegerType::U128 => Self::U128(source.load_value()?),
            IntegerType::ISize => Self::ISize(source.load_value()?),
            IntegerType::USize => Self::USize(source.load_value()?),
        };

        Ok(Some(value))
    }

    fn cast_to(
        self,
        destination_type: IntegerType,
        output_memory: &MemoryRef,
    ) -> Result<MemoryRef> {
        macro_rules! cast_to_type {
            ($type_:ty) => {
                match self {
                    Self::I8(source) => output_memory.store_and_clone(&(source as $type_)),
                    Self::I16(source) => output_memory.store_and_clone(&(source as $type_)),
                    Self::I32(source) => output_memory.store_and_clone(&(source as $type_)),
                    Self::I64(source) => output_memory.store_and_clone(&(source as $type_)),
                    Self::I128(source) => output_memory.store_and_clone(&(source as $type_)),
                    Self::U8(source) => output_memory.store_and_clone(&(source as $type_)),
                    Self::U16(source) => output_memory.store_and_clone(&(source as $type_)),
                    Self::U32(source) => output_memory.store_and_clone(&(source as $type_)),
                    Self::U64(source) => output_memory.store_and_clone(&(source as $type_)),
                    Self::U128(source) => output_memory.store_and_clone(&(source as $type_)),
                    Self::ISize(source) => output_memory.store_and_clone(&(source as $type_)),
                    Self::USize(source) => output_memory.store_and_clone(&(source as $type_)),
                }
            };
        }

        match destination_type {
            IntegerType::I8 => cast_to_type!(i8),
            IntegerType::I16 => cast_to_type!(i16),
            IntegerType::I32 => cast_to_type!(i32),
            IntegerType::I64 => cast_to_type!(i64),
            IntegerType::I128 => cast_to_type!(i128),
            IntegerType::U8 => cast_to_type!(u8),
            IntegerType::U16 => cast_to_type!(u16),
            IntegerType::U32 => cast_to_type!(u32),
            IntegerType::U64 => cast_to_type!(u64),
            IntegerType::U128 => cast_to_type!(u128),
            IntegerType::ISize => cast_to_type!(isize),
            IntegerType::USize => cast_to_type!(usize),
        }
    }
}
