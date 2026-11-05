use {
    crate::{
        bail,
        error::{ErrorLevel, Result, unsupported_spanless},
        execution::MemoryRef,
        packages::Definitions,
        scope_path::ScopePath,
        type_::{UnknownType, lang_type_scope},
    },
    derive_more::From,
    serde::{Deserialize, Serialize},
    std::fmt::{self, Display, Formatter},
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

    pub fn as_float(&self) -> Option<&FloatType> {
        if let Self::Float(v) = self {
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

    pub fn type_scope_path(&self) -> Option<ScopePath> {
        let name = match self {
            NumericType::Bool => "bool",
            NumericType::Char => "char",
            NumericType::Integer(type_) => match type_ {
                IntegerType::I8 => "i8",
                IntegerType::I16 => "i16",
                IntegerType::I32 => "i32",
                IntegerType::I64 => "i64",
                IntegerType::I128 => "i128",
                IntegerType::U8 => "u8",
                IntegerType::U16 => "u16",
                IntegerType::U32 => "u32",
                IntegerType::U64 => "u64",
                IntegerType::U128 => "u128",
                IntegerType::ISize => "isize",
                IntegerType::USize => "usize",
            },
            NumericType::Float(type_) => match type_ {
                FloatType::F16 => "f16",
                FloatType::F32 => "f32",
                FloatType::F64 => "f64",
                FloatType::F128 => "f128",
            },
            NumericType::UnknownInteger(_) | NumericType::UnknownFloat(_) => return None,
        };
        Some(lang_type_scope(name))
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

    pub fn display_value(&self, memory: &MemoryRef, context: Definitions<'_>) -> Result<String> {
        match self {
            NumericType::Bool => Ok(format!("{:?}", memory.load_value::<bool>()?)),
            NumericType::Char => Ok(format!("{:?}", memory.load_value::<char>()?)),
            NumericType::Integer(type_) => type_.display(memory, context),
            NumericType::Float(type_) => type_.display(memory, context),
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
            NumericType::Integer(type_) => write!(f, "{type_}"),
            NumericType::Float(type_) => write!(f, "{type_}"),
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

impl fmt::Display for IntegerType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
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
        }
    }
}

impl IntegerType {
    pub fn is_signed(&self) -> bool {
        matches!(
            self,
            IntegerType::I8
                | IntegerType::I16
                | IntegerType::I32
                | IntegerType::I64
                | IntegerType::I128
                | IntegerType::ISize
        )
    }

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

    /// Taken from the host type rather than stated here, the same way [`Self::byte_size`] is:
    /// that keeps the two in step and settles `i128`, whose alignment is 16 on some targets
    /// and 8 on others, without a target table.
    pub fn alignment(&self) -> usize {
        match self {
            IntegerType::I8 => align_of::<i8>(),
            IntegerType::I16 => align_of::<i16>(),
            IntegerType::I32 => align_of::<i32>(),
            IntegerType::I64 => align_of::<i64>(),
            IntegerType::I128 => align_of::<i128>(),
            IntegerType::U8 => align_of::<u8>(),
            IntegerType::U16 => align_of::<u16>(),
            IntegerType::U32 => align_of::<u32>(),
            IntegerType::U64 => align_of::<u64>(),
            IntegerType::U128 => align_of::<u128>(),
            IntegerType::ISize => align_of::<isize>(),
            IntegerType::USize => align_of::<usize>(),
        }
    }

    pub fn display(&self, memory: &MemoryRef, _context: Definitions<'_>) -> Result<String> {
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

impl fmt::Display for FloatType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FloatType::F16 => write!(f, "f16"),
            FloatType::F32 => write!(f, "f32"),
            FloatType::F64 => write!(f, "f64"),
            FloatType::F128 => write!(f, "f128"),
        }
    }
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

    pub fn alignment(&self) -> usize {
        match self {
            FloatType::F16 => 2,
            FloatType::F32 => align_of::<f32>(),
            FloatType::F64 => align_of::<f64>(),
            FloatType::F128 => 16,
        }
    }

    pub fn display(&self, memory: &MemoryRef, _context: Definitions<'_>) -> Result<String> {
        match self {
            FloatType::F16 => bail!(unsupported_spanless("f16 type", ErrorLevel::Detailed)),
            FloatType::F32 => Ok(format!("{:?}", memory.load_value::<f32>()?)),
            FloatType::F64 => Ok(format!("{:?}", memory.load_value::<f64>()?)),
            FloatType::F128 => bail!(unsupported_spanless("f16 type", ErrorLevel::Detailed)),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, From, Serialize, Deserialize)]
pub enum IntegerValue {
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

impl IntegerValue {
    pub fn type_(self) -> IntegerType {
        match self {
            IntegerValue::I8(_) => IntegerType::I8,
            IntegerValue::I16(_) => IntegerType::I16,
            IntegerValue::I32(_) => IntegerType::I32,
            IntegerValue::I64(_) => IntegerType::I64,
            IntegerValue::I128(_) => IntegerType::I128,
            IntegerValue::U8(_) => IntegerType::U8,
            IntegerValue::U16(_) => IntegerType::U16,
            IntegerValue::U32(_) => IntegerType::U32,
            IntegerValue::U64(_) => IntegerType::U64,
            IntegerValue::U128(_) => IntegerType::U128,
            IntegerValue::ISize(_) => IntegerType::ISize,
            IntegerValue::USize(_) => IntegerType::USize,
        }
    }

    /// The value's two's complement bits, as wide as its type: `-1i8` is `0xff`.
    pub fn to_bits(self) -> u128 {
        let bits = match self {
            IntegerValue::I8(value) => value as u128,
            IntegerValue::I16(value) => value as u128,
            IntegerValue::I32(value) => value as u128,
            IntegerValue::I64(value) => value as u128,
            IntegerValue::I128(value) => value as u128,
            IntegerValue::U8(value) => value.into(),
            IntegerValue::U16(value) => value.into(),
            IntegerValue::U32(value) => value.into(),
            IntegerValue::U64(value) => value.into(),
            IntegerValue::U128(value) => value,
            IntegerValue::ISize(value) => value as u128,
            IntegerValue::USize(value) => value as u128,
        };
        bits & (u128::MAX >> (128 - 8 * self.type_().byte_size()))
    }

    /// The value as a `usize`, when it is one.
    ///
    /// Deliberately not a widening conversion: a value of another integer type in a
    /// `usize` position is a type error that should not be papered over here.
    pub fn as_usize(self) -> Option<usize> {
        match self {
            IntegerValue::USize(value) => Some(value),
            _ => None,
        }
    }

    pub fn store(&self, memory: &MemoryRef) -> Result<()> {
        match self {
            IntegerValue::I8(value) => memory.store_value(value),
            IntegerValue::I16(value) => memory.store_value(value),
            IntegerValue::I32(value) => memory.store_value(value),
            IntegerValue::I64(value) => memory.store_value(value),
            IntegerValue::I128(value) => memory.store_value(value),
            IntegerValue::U8(value) => memory.store_value(value),
            IntegerValue::U16(value) => memory.store_value(value),
            IntegerValue::U32(value) => memory.store_value(value),
            IntegerValue::U64(value) => memory.store_value(value),
            IntegerValue::U128(value) => memory.store_value(value),
            IntegerValue::ISize(value) => memory.store_value(value),
            IntegerValue::USize(value) => memory.store_value(value),
        }
    }

    /// Read an integer of `type_` out of `memory`.
    pub fn load(type_: IntegerType, memory: &MemoryRef) -> Result<Self> {
        Ok(match type_ {
            IntegerType::I8 => memory.load_value::<i8>()?.into(),
            IntegerType::I16 => memory.load_value::<i16>()?.into(),
            IntegerType::I32 => memory.load_value::<i32>()?.into(),
            IntegerType::I64 => memory.load_value::<i64>()?.into(),
            IntegerType::I128 => memory.load_value::<i128>()?.into(),
            IntegerType::U8 => memory.load_value::<u8>()?.into(),
            IntegerType::U16 => memory.load_value::<u16>()?.into(),
            IntegerType::U32 => memory.load_value::<u32>()?.into(),
            IntegerType::U64 => memory.load_value::<u64>()?.into(),
            IntegerType::U128 => memory.load_value::<u128>()?.into(),
            IntegerType::ISize => memory.load_value::<isize>()?.into(),
            IntegerType::USize => memory.load_value::<usize>()?.into(),
        })
    }
}

impl Display for IntegerValue {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::I8(v) => write!(f, "{v}"),
            Self::I16(v) => write!(f, "{v}"),
            Self::I32(v) => write!(f, "{v}"),
            Self::I64(v) => write!(f, "{v}"),
            Self::I128(v) => write!(f, "{v}"),
            Self::U8(v) => write!(f, "{v}"),
            Self::U16(v) => write!(f, "{v}"),
            Self::U32(v) => write!(f, "{v}"),
            Self::U64(v) => write!(f, "{v}"),
            Self::U128(v) => write!(f, "{v}"),
            Self::ISize(v) => write!(f, "{v}"),
            Self::USize(v) => write!(f, "{v}"),
        }
    }
}
