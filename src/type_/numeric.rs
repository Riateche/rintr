use {
    crate::{
        bail,
        context::InterpreterContext,
        ensure,
        error::{Context, ErrorLevel, Result, unsupported},
        execution::MemoryRef,
        type_::UnknownType,
        value::Value,
    },
    core::fmt,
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

    pub fn is_unknown(&self) -> bool {
        match self {
            NumericType::Bool
            | NumericType::Char
            | NumericType::Integer(_)
            | NumericType::Float(_) => false,
            NumericType::UnknownInteger(_) | NumericType::UnknownFloat(_) => true,
        }
    }

    pub fn try_byte_size(&self) -> Result<usize> {
        match self {
            NumericType::Bool => Ok(size_of::<bool>()),
            NumericType::Char => Ok(size_of::<char>()),
            NumericType::Integer(type_) => Ok(type_.byte_size()),
            NumericType::Float(type_) => Ok(type_.byte_size()),
            // These types should not appear during execution.
            NumericType::UnknownInteger(_) => bail!(ErrorLevel::Detailed, "unknown integer type"),
            NumericType::UnknownFloat(_) => bail!(ErrorLevel::Detailed, "unknown float type"),
        }
    }

    pub fn value_from_bytes(&self, span: &Span, bytes: &[u8]) -> Result<Box<dyn Value>> {
        match self {
            NumericType::Bool => {
                ensure!(
                    bytes.len() == 1,
                    ErrorLevel::Detailed,
                    "invalid bytes length"
                );
                let value = match bytes[0] {
                    1 => true,
                    0 => false,
                    _ => bail!(
                        ErrorLevel::Detailed,
                        "invalid byte value for bool: {}",
                        bytes[0]
                    ),
                };
                Ok(Box::new(value))
            }
            NumericType::Char => {
                let value = u32::from_ne_bytes(
                    bytes
                        .try_into()
                        .context(ErrorLevel::Detailed, "invalid bytes length")?,
                );
                let value =
                    char::try_from(value).context(ErrorLevel::Detailed, "invalid char value")?;
                Ok(Box::new(value))
            }
            NumericType::Integer(type_) => type_.value_from_bytes(span, bytes),
            NumericType::Float(_type_) => {
                bail!(unsupported(span, "float from bytes", ErrorLevel::Detailed))
            }
            NumericType::UnknownInteger(_) => bail!(ErrorLevel::Detailed, "unknown integer type"),
            NumericType::UnknownFloat(_) => bail!(ErrorLevel::Detailed, "unknown float type"),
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

    pub fn description_for_error(&self) -> String {
        match self {
            NumericType::Bool => "primitive type `bool`".into(),
            NumericType::Char => "primitive type `char`".into(),
            NumericType::Integer(type_) => match type_ {
                IntegerType::I8 => "primitive type `i8`".into(),
                IntegerType::I16 => "primitive type `i16`".into(),
                IntegerType::I32 => "primitive type `i32`".into(),
                IntegerType::I64 => "primitive type `i64`".into(),
                IntegerType::I128 => "primitive type `i128`".into(),
                IntegerType::U8 => "primitive type `u8`".into(),
                IntegerType::U16 => "primitive type `u16`".into(),
                IntegerType::U32 => "primitive type `u32`".into(),
                IntegerType::U64 => "primitive type `u64`".into(),
                IntegerType::U128 => "primitive type `u128`".into(),
                IntegerType::ISize => "primitive type `isize`".into(),
                IntegerType::USize => "primitive type `usize`".into(),
            },
            NumericType::Float(type_) => match type_ {
                FloatType::F16 => "primitive type `f16`".into(),
                FloatType::F32 => "primitive type `f32`".into(),
                FloatType::F64 => "primitive type `f64`".into(),
                FloatType::F128 => "primitive type `f128`".into(),
            },
            NumericType::UnknownInteger(_) => "unknown integer type".into(),
            NumericType::UnknownFloat(_) => "unknown float type".into(),
        }
    }

    pub fn display(
        &self,
        memory: &MemoryRef,
        context: &InterpreterContext,
        span: &Span,
    ) -> Result<String> {
        match self {
            NumericType::Bool => Ok(format!("{:?}", memory.load_value::<bool>()?)),
            NumericType::Char => Ok(format!("{:?}", memory.load_value::<char>()?)),
            NumericType::Integer(type_) => type_.display(memory, context, span),
            NumericType::Float(type_) => type_.display(memory, context, span),
            NumericType::UnknownInteger(_) | NumericType::UnknownFloat(_) => {
                bail!(ErrorLevel::Detailed, "invalid runtime type: {:?}", self)
            }
        }
    }
}

impl fmt::Display for NumericType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NumericType::Bool => write!(f, "bool"),
            NumericType::Char => write!(f, "char"),
            NumericType::Integer(type_) => match type_ {
                IntegerType::I8 => write!(f, "i8"),
                IntegerType::I16 => write!(f, "i16"),
                IntegerType::I32 => write!(f, "i32"),
                IntegerType::I64 => write!(f, "i64"),
                IntegerType::I128 => write!(f, "i128"),
                IntegerType::U8 => write!(f, "u8"),
                IntegerType::U16 => write!(f, "u16"),
                IntegerType::U32 => write!(f, "u32"),
                IntegerType::U64 => write!(f, "u64"),
                IntegerType::U128 => write!(f, "u128"),
                IntegerType::ISize => write!(f, "isize"),
                IntegerType::USize => write!(f, "usize"),
            },
            NumericType::Float(type_) => match type_ {
                FloatType::F16 => write!(f, "f16"),
                FloatType::F32 => write!(f, "f32"),
                FloatType::F64 => write!(f, "f64"),
                FloatType::F128 => write!(f, "f128"),
            },
            NumericType::UnknownInteger(_) => write!(f, "_integer_"),
            NumericType::UnknownFloat(_) => write!(f, "_float_"),
        }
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
                    .context(ErrorLevel::Detailed, "invalid bytes length")?,
            ))),
            IntegerType::I16 => Ok(Box::new(i16::from_ne_bytes(
                bytes
                    .try_into()
                    .context(ErrorLevel::Detailed, "invalid bytes length")?,
            ))),
            IntegerType::I32 => Ok(Box::new(i32::from_ne_bytes(
                bytes
                    .try_into()
                    .context(ErrorLevel::Detailed, "invalid bytes length")?,
            ))),
            IntegerType::I64 => Ok(Box::new(i64::from_ne_bytes(
                bytes
                    .try_into()
                    .context(ErrorLevel::Detailed, "invalid bytes length")?,
            ))),
            IntegerType::I128 => Ok(Box::new(i128::from_ne_bytes(
                bytes
                    .try_into()
                    .context(ErrorLevel::Detailed, "invalid bytes length")?,
            ))),
            IntegerType::U8 => Ok(Box::new(u8::from_ne_bytes(
                bytes
                    .try_into()
                    .context(ErrorLevel::Detailed, "invalid bytes length")?,
            ))),
            IntegerType::U16 => Ok(Box::new(u16::from_ne_bytes(
                bytes
                    .try_into()
                    .context(ErrorLevel::Detailed, "invalid bytes length")?,
            ))),
            IntegerType::U32 => Ok(Box::new(u32::from_ne_bytes(
                bytes
                    .try_into()
                    .context(ErrorLevel::Detailed, "invalid bytes length")?,
            ))),
            IntegerType::U64 => Ok(Box::new(u64::from_ne_bytes(
                bytes
                    .try_into()
                    .context(ErrorLevel::Detailed, "invalid bytes length")?,
            ))),
            IntegerType::U128 => Ok(Box::new(u128::from_ne_bytes(
                bytes
                    .try_into()
                    .context(ErrorLevel::Detailed, "invalid bytes length")?,
            ))),
            IntegerType::ISize => Ok(Box::new(isize::from_ne_bytes(
                bytes
                    .try_into()
                    .context(ErrorLevel::Detailed, "invalid bytes length")?,
            ))),
            IntegerType::USize => Ok(Box::new(usize::from_ne_bytes(
                bytes
                    .try_into()
                    .context(ErrorLevel::Detailed, "invalid bytes length")?,
            ))),
        }
    }

    pub fn display(
        &self,
        memory: &MemoryRef,
        _context: &InterpreterContext,
        _span: &Span,
    ) -> Result<String> {
        match self {
            IntegerType::I8 => Ok(format!("{:?}", memory.load_value::<i8>()?)),
            IntegerType::I16 => Ok(format!("{:?}", memory.load_value::<i16>()?)),
            IntegerType::I32 => Ok(format!("{:?}", memory.load_value::<i32>()?)),
            IntegerType::I64 => Ok(format!("{:?}", memory.load_value::<i64>()?)),
            IntegerType::I128 => Ok(format!("{:?}", memory.load_value::<i128>()?)),
            IntegerType::U8 => Ok(format!("{:?}", memory.load_value::<u8>()?)),
            IntegerType::U16 => Ok(format!("{:?}", memory.load_value::<u16>()?)),
            IntegerType::U32 => Ok(format!("{:?}", memory.load_value::<u32>()?)),
            IntegerType::U64 => Ok(format!("{:?}", memory.load_value::<u64>()?)),
            IntegerType::U128 => Ok(format!("{:?}", memory.load_value::<u128>()?)),
            IntegerType::ISize => Ok(format!("{:?}", memory.load_value::<isize>()?)),
            IntegerType::USize => Ok(format!("{:?}", memory.load_value::<usize>()?)),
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

    pub fn display(
        &self,
        memory: &MemoryRef,
        _context: &InterpreterContext,
        span: &Span,
    ) -> Result<String> {
        match self {
            FloatType::F16 => bail!(unsupported(span, "f16 type", ErrorLevel::Detailed)),
            FloatType::F32 => Ok(format!("{:?}", memory.load_value::<f32>()?)),
            FloatType::F64 => Ok(format!("{:?}", memory.load_value::<f64>()?)),
            FloatType::F128 => bail!(unsupported(span, "f16 type", ErrorLevel::Detailed)),
        }
    }
}
