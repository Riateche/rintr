use {
    crate::{error::unsupported, value::Value},
    anyhow::{Context, bail, ensure},
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
};

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum NumericType {
    Bool,
    Char,
    Integer(IntegerType),
    Float(FloatType),
}

impl NumericType {
    pub fn as_integer(&self) -> Option<&IntegerType> {
        if let Self::Integer(v) = self {
            Some(v)
        } else {
            None
        }
    }

    pub fn value_from_bytes(&self, span: &Span, bytes: &[u8]) -> anyhow::Result<Box<dyn Value>> {
        match self {
            NumericType::Bool => {
                ensure!(bytes.len() == 1, "invalid bytes length");
                let value = match bytes[0] {
                    1 => true,
                    0 => false,
                    _ => bail!("invalid byte value for bool: {}", bytes[0]),
                };
                Ok(Box::new(value))
            }
            NumericType::Char => {
                let value = u32::from_ne_bytes(bytes.try_into()?);
                let value = char::try_from(value)?;
                Ok(Box::new(value))
            }
            NumericType::Integer(type_) => type_.value_from_bytes(span, bytes),
            NumericType::Float(_type_) => bail!(unsupported(span, "float from bytes")),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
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
    pub fn value_from_bytes(&self, _span: &Span, bytes: &[u8]) -> anyhow::Result<Box<dyn Value>> {
        match self {
            IntegerType::I8 => Ok(Box::new(i8::from_ne_bytes(
                bytes.try_into().context("invalid bytes length")?,
            ))),
            IntegerType::I16 => Ok(Box::new(i16::from_ne_bytes(
                bytes.try_into().context("invalid bytes length")?,
            ))),
            IntegerType::I32 => Ok(Box::new(i32::from_ne_bytes(
                bytes.try_into().context("invalid bytes length")?,
            ))),
            IntegerType::I64 => Ok(Box::new(i64::from_ne_bytes(
                bytes.try_into().context("invalid bytes length")?,
            ))),
            IntegerType::I128 => Ok(Box::new(i128::from_ne_bytes(
                bytes.try_into().context("invalid bytes length")?,
            ))),
            IntegerType::U8 => Ok(Box::new(u8::from_ne_bytes(
                bytes.try_into().context("invalid bytes length")?,
            ))),
            IntegerType::U16 => Ok(Box::new(u16::from_ne_bytes(
                bytes.try_into().context("invalid bytes length")?,
            ))),
            IntegerType::U32 => Ok(Box::new(u32::from_ne_bytes(
                bytes.try_into().context("invalid bytes length")?,
            ))),
            IntegerType::U64 => Ok(Box::new(u64::from_ne_bytes(
                bytes.try_into().context("invalid bytes length")?,
            ))),
            IntegerType::U128 => Ok(Box::new(u128::from_ne_bytes(
                bytes.try_into().context("invalid bytes length")?,
            ))),
            IntegerType::ISize => Ok(Box::new(isize::from_ne_bytes(
                bytes.try_into().context("invalid bytes length")?,
            ))),
            IntegerType::USize => Ok(Box::new(usize::from_ne_bytes(
                bytes.try_into().context("invalid bytes length")?,
            ))),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum FloatType {
    F16,
    F32,
    F64,
    F128,
}
