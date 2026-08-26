use {
    crate::{
        bail,
        error::{Context, Error, ErrorId, ErrorLevel, Result},
        execution::MemoryRef,
        type_::{IntegerType, Type},
        value::ValueBox,
    },
    proc_macro2::Span,
    syn::spanned::Spanned,
};

/// Cast `source` to `destination_type`.
pub fn cast_value(
    source: &ValueBox,
    destination_type: &Type,
    span: &impl Spanned,
    error_level: ErrorLevel,
) -> Result<ValueBox> {
    if let Some(source_value) = CastSourceValue::load(source, &span.span())? {
        if let Some(destination_int_type) =
            destination_type.as_numeric().and_then(|t| t.as_integer())
        {
            return Ok(source_value.cast_to(*destination_int_type));
        }
    }

    bail!(Error::new(
        ErrorId::InvalidCast,
        span,
        format!(
            "unable to cast from {} to {}",
            source.type_().description_for_error(),
            destination_type.description_for_error()
        ),
        "an `as` expression can only be used to convert between primitive types or to coerce to a specific trait object",
        error_level
    ));
}

/// Cast `source` to `destination_type`.
pub fn cast_value2(
    source: &MemoryRef,
    source_type: &Type,
    output_memory: &MemoryRef,
    destination_type: &Type,
    span: &impl Spanned,
    error_level: ErrorLevel,
) -> Result<MemoryRef> {
    if let Some(source_value) = CastSourceValue::load2(source, source_type, &span.span())? {
        if let Some(destination_int_type) =
            destination_type.as_numeric().and_then(|t| t.as_integer())
        {
            return source_value.cast_to2(*destination_int_type, output_memory);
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

#[derive(Debug, Clone)]
enum CastSourceValue {
    I8(i8),
    I16(i16),
    I32(i32),
    I64(i64),
    I128(i128),
    U8(u8),
    U16(u16),
    U32(u32),
    U64(u64),
    U128(u128),
    ISize(isize),
    USize(usize),
}

impl CastSourceValue {
    fn load(source: &ValueBox, span: &Span) -> Result<Option<Self>> {
        let Some(type_) = source.type_().as_numeric().and_then(|t| t.as_integer()) else {
            // Only integers are supported for now.
            return Ok(None);
        };

        let source = source.try_read(span)?;

        let err = "value downcast failed";
        let value = match type_ {
            IntegerType::I8 => Self::I8(
                *source
                    .downcast_ref::<i8>()
                    .context(ErrorLevel::Detailed, err)?,
            ),
            IntegerType::I16 => Self::I16(
                *source
                    .downcast_ref::<i16>()
                    .context(ErrorLevel::Detailed, err)?,
            ),
            IntegerType::I32 => Self::I32(
                *source
                    .downcast_ref::<i32>()
                    .context(ErrorLevel::Detailed, err)?,
            ),
            IntegerType::I64 => Self::I64(
                *source
                    .downcast_ref::<i64>()
                    .context(ErrorLevel::Detailed, err)?,
            ),
            IntegerType::I128 => Self::I128(
                *source
                    .downcast_ref::<i128>()
                    .context(ErrorLevel::Detailed, err)?,
            ),
            IntegerType::U8 => Self::U8(
                *source
                    .downcast_ref::<u8>()
                    .context(ErrorLevel::Detailed, err)?,
            ),
            IntegerType::U16 => Self::U16(
                *source
                    .downcast_ref::<u16>()
                    .context(ErrorLevel::Detailed, err)?,
            ),
            IntegerType::U32 => Self::U32(
                *source
                    .downcast_ref::<u32>()
                    .context(ErrorLevel::Detailed, err)?,
            ),
            IntegerType::U64 => Self::U64(
                *source
                    .downcast_ref::<u64>()
                    .context(ErrorLevel::Detailed, err)?,
            ),
            IntegerType::U128 => Self::U128(
                *source
                    .downcast_ref::<u128>()
                    .context(ErrorLevel::Detailed, err)?,
            ),
            IntegerType::ISize => Self::ISize(
                *source
                    .downcast_ref::<isize>()
                    .context(ErrorLevel::Detailed, err)?,
            ),
            IntegerType::USize => Self::USize(
                *source
                    .downcast_ref::<usize>()
                    .context(ErrorLevel::Detailed, err)?,
            ),
        };

        Ok(Some(value))
    }

    fn load2(source: &MemoryRef, source_type: &Type, span: &Span) -> Result<Option<Self>> {
        let Some(type_) = source_type.as_numeric().and_then(|t| t.as_integer()) else {
            // Only integers are supported for now.
            return Ok(None);
        };

        let value = match type_ {
            IntegerType::I8 => Self::I8(source.load_i8()?),
            IntegerType::I16 => Self::I16(source.load_i16()?),
            IntegerType::I32 => Self::I32(source.load_i32()?),
            IntegerType::I64 => Self::I64(source.load_i64()?),
            IntegerType::I128 => Self::I128(source.load_i128()?),
            IntegerType::U8 => Self::U8(source.load_u8()?),
            IntegerType::U16 => Self::U16(source.load_u16()?),
            IntegerType::U32 => Self::U32(source.load_u32()?),
            IntegerType::U64 => Self::U64(source.load_u64()?),
            IntegerType::U128 => Self::U128(source.load_u128()?),
            IntegerType::ISize => Self::ISize(source.load_isize()?),
            IntegerType::USize => Self::USize(source.load_usize()?),
        };

        Ok(Some(value))
    }

    fn cast_to(self, destination_type: IntegerType) -> ValueBox {
        macro_rules! cast_to_type {
            ($type_:ty) => {
                match self {
                    Self::I8(source) => source as $type_,
                    Self::I16(source) => source as $type_,
                    Self::I32(source) => source as $type_,
                    Self::I64(source) => source as $type_,
                    Self::I128(source) => source as $type_,
                    Self::U8(source) => source as $type_,
                    Self::U16(source) => source as $type_,
                    Self::U32(source) => source as $type_,
                    Self::U64(source) => source as $type_,
                    Self::U128(source) => source as $type_,
                    Self::ISize(source) => source as $type_,
                    Self::USize(source) => source as $type_,
                }
            };
        }

        match destination_type {
            IntegerType::I8 => ValueBox::new(cast_to_type!(i8)),
            IntegerType::I16 => ValueBox::new(cast_to_type!(i16)),
            IntegerType::I32 => ValueBox::new(cast_to_type!(i32)),
            IntegerType::I64 => ValueBox::new(cast_to_type!(i64)),
            IntegerType::I128 => ValueBox::new(cast_to_type!(i128)),
            IntegerType::U8 => ValueBox::new(cast_to_type!(u8)),
            IntegerType::U16 => ValueBox::new(cast_to_type!(u16)),
            IntegerType::U32 => ValueBox::new(cast_to_type!(u32)),
            IntegerType::U64 => ValueBox::new(cast_to_type!(u64)),
            IntegerType::U128 => ValueBox::new(cast_to_type!(u128)),
            IntegerType::ISize => ValueBox::new(cast_to_type!(isize)),
            IntegerType::USize => ValueBox::new(cast_to_type!(usize)),
        }
    }

    fn cast_to2(
        self,
        destination_type: IntegerType,
        output_memory: &MemoryRef,
    ) -> Result<MemoryRef> {
        macro_rules! cast_to_type {
            ($type_:ty, $store:ident) => {
                match self {
                    Self::I8(source) => output_memory.$store(source as $type_)?,
                    Self::I16(source) => output_memory.$store(source as $type_)?,
                    Self::I32(source) => output_memory.$store(source as $type_)?,
                    Self::I64(source) => output_memory.$store(source as $type_)?,
                    Self::I128(source) => output_memory.$store(source as $type_)?,
                    Self::U8(source) => output_memory.$store(source as $type_)?,
                    Self::U16(source) => output_memory.$store(source as $type_)?,
                    Self::U32(source) => output_memory.$store(source as $type_)?,
                    Self::U64(source) => output_memory.$store(source as $type_)?,
                    Self::U128(source) => output_memory.$store(source as $type_)?,
                    Self::ISize(source) => output_memory.$store(source as $type_)?,
                    Self::USize(source) => output_memory.$store(source as $type_)?,
                }
            };
        }

        match destination_type {
            IntegerType::I8 => cast_to_type!(i8, store_i8),
            IntegerType::I16 => cast_to_type!(i16, store_i16),
            IntegerType::I32 => cast_to_type!(i32, store_i32),
            IntegerType::I64 => cast_to_type!(i64, store_i64),
            IntegerType::I128 => cast_to_type!(i128, store_i128),
            IntegerType::U8 => cast_to_type!(u8, store_u8),
            IntegerType::U16 => cast_to_type!(u16, store_u16),
            IntegerType::U32 => cast_to_type!(u32, store_u32),
            IntegerType::U64 => cast_to_type!(u64, store_u64),
            IntegerType::U128 => cast_to_type!(u128, store_u128),
            IntegerType::ISize => cast_to_type!(isize, store_isize),
            IntegerType::USize => cast_to_type!(usize, store_usize),
        }
        Ok(output_memory.clone())
    }
}
