use {
    crate::{
        bail1, ensure1,
        error::{Context1, ErrorLevel, Result, unsupported},
        type_::UnknownType,
        value::Value,
    },
    derive_more::From,
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, From, Serialize, Deserialize)]
pub enum NumericType {
    Bool,
    Char,
    Integer(IntegerType),
    #[from(ignore)]
    UnknownInteger(UnknownType),
    Float(FloatType),
    #[from(ignore)]
    UnknownFloat(UnknownType),
}

impl NumericType {
    pub fn as_integer(&self) -> Option<&IntegerType> {
        if let Self::Integer(v) = self {
            Some(v)
        } else {
            None
        }
    }

    #[expect(dead_code)]
    pub fn is_unknown(&self) -> bool {
        match self {
            NumericType::Bool
            | NumericType::Char
            | NumericType::Integer(_)
            | NumericType::Float(_) => false,
            NumericType::UnknownInteger(_) | NumericType::UnknownFloat(_) => true,
        }
    }

    pub fn byte_size(&self) -> Result<usize> {
        match self {
            NumericType::Bool => Ok(size_of::<bool>()),
            NumericType::Char => Ok(size_of::<char>()),
            NumericType::Integer(type_) => Ok(type_.byte_size()),
            NumericType::Float(type_) => Ok(type_.byte_size()),
            // These types should not appear during execution.
            NumericType::UnknownInteger(_) => bail1!(ErrorLevel::Detailed, "unknown integer type"),
            NumericType::UnknownFloat(_) => bail1!(ErrorLevel::Detailed, "unknown float type"),
        }
    }

    pub fn value_from_bytes(&self, span: &Span, bytes: &[u8]) -> Result<Box<dyn Value>> {
        match self {
            NumericType::Bool => {
                ensure1!(
                    bytes.len() == 1,
                    ErrorLevel::Detailed,
                    "invalid bytes length"
                );
                let value = match bytes[0] {
                    1 => true,
                    0 => false,
                    _ => bail1!(
                        ErrorLevel::Detailed,
                        format!("invalid byte value for bool: {}", bytes[0])
                    ),
                };
                Ok(Box::new(value))
            }
            NumericType::Char => {
                let value = u32::from_ne_bytes(
                    bytes
                        .try_into()
                        .context1(ErrorLevel::Detailed, "invalid bytes length")?,
                );
                let value =
                    char::try_from(value).context1(ErrorLevel::Detailed, "invalid char value")?;
                Ok(Box::new(value))
            }
            NumericType::Integer(type_) => type_.value_from_bytes(span, bytes),
            NumericType::Float(_type_) => {
                bail1!(unsupported(span, "float from bytes", ErrorLevel::Detailed))
            }
            NumericType::UnknownInteger(_) => bail1!(ErrorLevel::Detailed, "unknown integer type"),
            NumericType::UnknownFloat(_) => bail1!(ErrorLevel::Detailed, "unknown float type"),
        }
    }

    /// Returns `true` if the numeric type is [`Integer`].
    ///
    /// [`Integer`]: NumericType::Integer
    #[must_use]
    pub fn is_known_integer(&self) -> bool {
        matches!(self, Self::Integer(..))
    }

    /// Returns `true` if the numeric type is [`Float`].
    ///
    /// [`Float`]: NumericType::Float
    #[must_use]
    pub fn is_known_float(&self) -> bool {
        matches!(self, Self::Float(..))
    }

    /// Returns `true` if the numeric type is [`UnknownInteger`].
    ///
    /// [`UnknownInteger`]: NumericType::UnknownInteger
    #[must_use]
    pub fn is_unknown_integer(&self) -> bool {
        matches!(self, Self::UnknownInteger(..))
    }

    /// Returns `true` if the numeric type is [`UnknownFloat`].
    ///
    /// [`UnknownFloat`]: NumericType::UnknownFloat
    #[must_use]
    pub fn is_unknown_float(&self) -> bool {
        matches!(self, Self::UnknownFloat(..))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum IntegerType {
    I8,
    I16,
    I32,
    I64,
    I128,
    U8,
    U16,
    U32,
    U64,
    U128,
    ISize,
    USize,
}

impl IntegerType {
    pub fn byte_size(&self) -> usize {
        match self {
            IntegerType::I8 => size_of::<i8>(),
            IntegerType::I16 => size_of::<i16>(),
            IntegerType::I32 => size_of::<i32>(),
            IntegerType::I64 => size_of::<i64>(),
            IntegerType::I128 => size_of::<i128>(),
            IntegerType::U8 => size_of::<u8>(),
            IntegerType::U16 => size_of::<u16>(),
            IntegerType::U32 => size_of::<u32>(),
            IntegerType::U64 => size_of::<u64>(),
            IntegerType::U128 => size_of::<u128>(),
            IntegerType::ISize => size_of::<isize>(),
            IntegerType::USize => size_of::<usize>(),
        }
    }

    pub fn value_from_bytes(&self, _span: &Span, bytes: &[u8]) -> Result<Box<dyn Value>> {
        match self {
            IntegerType::I8 => Ok(Box::new(i8::from_ne_bytes(
                bytes
                    .try_into()
                    .context1(ErrorLevel::Detailed, "invalid bytes length")?,
            ))),
            IntegerType::I16 => Ok(Box::new(i16::from_ne_bytes(
                bytes
                    .try_into()
                    .context1(ErrorLevel::Detailed, "invalid bytes length")?,
            ))),
            IntegerType::I32 => Ok(Box::new(i32::from_ne_bytes(
                bytes
                    .try_into()
                    .context1(ErrorLevel::Detailed, "invalid bytes length")?,
            ))),
            IntegerType::I64 => Ok(Box::new(i64::from_ne_bytes(
                bytes
                    .try_into()
                    .context1(ErrorLevel::Detailed, "invalid bytes length")?,
            ))),
            IntegerType::I128 => Ok(Box::new(i128::from_ne_bytes(
                bytes
                    .try_into()
                    .context1(ErrorLevel::Detailed, "invalid bytes length")?,
            ))),
            IntegerType::U8 => Ok(Box::new(u8::from_ne_bytes(
                bytes
                    .try_into()
                    .context1(ErrorLevel::Detailed, "invalid bytes length")?,
            ))),
            IntegerType::U16 => Ok(Box::new(u16::from_ne_bytes(
                bytes
                    .try_into()
                    .context1(ErrorLevel::Detailed, "invalid bytes length")?,
            ))),
            IntegerType::U32 => Ok(Box::new(u32::from_ne_bytes(
                bytes
                    .try_into()
                    .context1(ErrorLevel::Detailed, "invalid bytes length")?,
            ))),
            IntegerType::U64 => Ok(Box::new(u64::from_ne_bytes(
                bytes
                    .try_into()
                    .context1(ErrorLevel::Detailed, "invalid bytes length")?,
            ))),
            IntegerType::U128 => Ok(Box::new(u128::from_ne_bytes(
                bytes
                    .try_into()
                    .context1(ErrorLevel::Detailed, "invalid bytes length")?,
            ))),
            IntegerType::ISize => Ok(Box::new(isize::from_ne_bytes(
                bytes
                    .try_into()
                    .context1(ErrorLevel::Detailed, "invalid bytes length")?,
            ))),
            IntegerType::USize => Ok(Box::new(usize::from_ne_bytes(
                bytes
                    .try_into()
                    .context1(ErrorLevel::Detailed, "invalid bytes length")?,
            ))),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum FloatType {
    F16,
    F32,
    F64,
    F128,
}

impl FloatType {
    pub fn byte_size(&self) -> usize {
        match self {
            FloatType::F16 => 2,
            FloatType::F32 => size_of::<f32>(),
            FloatType::F64 => size_of::<f64>(),
            FloatType::F128 => 16,
        }
    }
}
