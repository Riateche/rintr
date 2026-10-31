//! Performing the conversion an `as` expression was resolved to.
//!
//! Nothing here decides anything. Type check picked the [`CastAction`], so each arm below
//! is a conversion that is known to be valid and known to
//! fit: the only work left is moving bytes and letting the host's own `as` do the arithmetic.

use crate::{
    bail,
    definitions::EnumVariantDiscriminantValue,
    error::{Context, ErrorLevel, Result},
    execution::MemoryRef,
    type_::{FloatType, IntegerType, IntegerValue},
    type_check::{CastAction, NumberSource, NumberTarget},
};

/// `value as $target` over every integer variant.
macro_rules! integer_as {
    ($value:expr, $target:ty) => {
        match $value {
            IntegerValue::I8(v) => v as $target,
            IntegerValue::I16(v) => v as $target,
            IntegerValue::I32(v) => v as $target,
            IntegerValue::I64(v) => v as $target,
            IntegerValue::I128(v) => v as $target,
            IntegerValue::U8(v) => v as $target,
            IntegerValue::U16(v) => v as $target,
            IntegerValue::U32(v) => v as $target,
            IntegerValue::U64(v) => v as $target,
            IntegerValue::U128(v) => v as $target,
            IntegerValue::ISize(v) => v as $target,
            IntegerValue::USize(v) => v as $target,
        }
    };
}

/// Convert the value at `source` into `output`, as `action` says.
pub fn cast_value(source: &MemoryRef, output: &MemoryRef, action: &CastAction) -> Result<()> {
    let word = size_of::<usize>();
    match action {
        CastAction::Bits => output.set_from(source)?,
        // The address stands; how many elements it covered is not asked again.
        CastAction::Thin => output.set_from(&source.slice(..word)?)?,
        // Nothing behind the pointer is converted: the address is copied as it stands, and
        // the array's length becomes the pointer's.
        CastAction::Unsize(length) => {
            let count = length
                .as_usize()
                .context(ErrorLevel::Detailed, "array length is not a concrete value")?;
            output.slice(..word)?.set_from(&source.slice(..word)?)?;
            output.slice(word..2 * word)?.store_value(&count)?;
        }
        // The address stands as it is and a pointer to the vtable becomes the metadata, the
        // same shape as a slice's length above.
        CastAction::UnsizeToDyn { vtable, .. } => {
            let vtable = vtable.context(
                ErrorLevel::Detailed,
                "a trait object cast reached execution without a vtable",
            )?;
            output.slice(..word)?.set_from(&source.slice(..word)?)?;
            output.slice(word..2 * word)?.store_value(&vtable)?;
        }
        // Type check only builds this for an operand no value of which can exist, so
        // arriving here means something produced one.
        CastAction::Uninhabited => bail!(
            ErrorLevel::Detailed,
            "a value of an uninhabited type encountered at runtime"
        ),
        CastAction::Number { from, to } => {
            let value = ScalarValue::load(source, *from)?;
            value.store(output, *to)?;
        }
    }
    Ok(())
}

/// A scalar in flight between the two ends of a numeric cast.
///
/// Floats are kept apart rather than widened to `f64` throughout: `f32 as u32`
/// and `f64 as u32` saturate at the same bound but round differently on the way.
#[derive(Debug, Clone, Copy)]
enum ScalarValue {
    Integer(IntegerValue),
    F32(f32),
    F64(f64),
}

impl ScalarValue {
    fn load(source: &MemoryRef, from: NumberSource) -> Result<Self> {
        let value = match from {
            NumberSource::Bool => {
                Self::Integer(IntegerValue::U8(source.load_value::<bool>()?.into()))
            }
            NumberSource::Char => {
                Self::Integer(IntegerValue::U32(source.load_value::<char>()?.into()))
            }
            NumberSource::Integer(type_) => Self::Integer(load_integer(source, type_)?),
            NumberSource::Float(FloatType::F32) => Self::F32(source.load_value()?),
            NumberSource::Float(FloatType::F64) => Self::F64(source.load_value()?),
            // Type check refuses a cast that mentions either, so neither can arrive here.
            NumberSource::Float(FloatType::F16 | FloatType::F128) => {
                bail!(ErrorLevel::Detailed, "unsupported float type in a cast")
            }
            NumberSource::Address => {
                Self::Integer(IntegerValue::USize(source.load_value::<usize>()?))
            }
            NumberSource::Discriminant(type_) => {
                Self::Integer(EnumVariantDiscriminantValue::load_from_memory(
                    &source.slice(..type_.byte_size())?,
                    type_,
                )?)
            }
            // A single-variant enum with no `#[repr]` occupies no bytes, so there is nothing
            // to read: the value came from the definition during analysis.
            NumberSource::Constant(value) => Self::Integer(value),
        };
        Ok(value)
    }

    fn store(self, output: &MemoryRef, to: NumberTarget) -> Result<()> {
        match to {
            NumberTarget::Integer(type_) => self.store_integer(output, type_),
            NumberTarget::Address => self.store_integer(output, IntegerType::USize),
            NumberTarget::Float(FloatType::F32) => output.store_value(&self.to_f32()),
            NumberTarget::Float(FloatType::F64) => output.store_value(&self.to_f64()),
            NumberTarget::Float(FloatType::F16 | FloatType::F128) => {
                bail!(ErrorLevel::Detailed, "unsupported float type in a cast")
            }
            // Only `u8` reaches `char`, so every value is a valid scalar value.
            NumberTarget::Char => {
                let byte = match self {
                    Self::Integer(IntegerValue::U8(value)) => value,
                    _ => bail!(ErrorLevel::Detailed, "only `u8` can be cast to `char`"),
                };
                output.store_value(&char::from(byte))
            }
        }
    }

    /// The host's own `as`, which is exactly the semantics being interpreted: an integer
    /// truncates or sign-extends, a float saturates at the bounds and turns NaN into zero.
    fn store_integer(self, output: &MemoryRef, type_: IntegerType) -> Result<()> {
        macro_rules! store_as {
            ($target:ty) => {
                match self {
                    Self::Integer(IntegerValue::I8(v)) => output.store_value(&(v as $target)),
                    Self::Integer(IntegerValue::I16(v)) => output.store_value(&(v as $target)),
                    Self::Integer(IntegerValue::I32(v)) => output.store_value(&(v as $target)),
                    Self::Integer(IntegerValue::I64(v)) => output.store_value(&(v as $target)),
                    Self::Integer(IntegerValue::I128(v)) => output.store_value(&(v as $target)),
                    Self::Integer(IntegerValue::U8(v)) => output.store_value(&(v as $target)),
                    Self::Integer(IntegerValue::U16(v)) => output.store_value(&(v as $target)),
                    Self::Integer(IntegerValue::U32(v)) => output.store_value(&(v as $target)),
                    Self::Integer(IntegerValue::U64(v)) => output.store_value(&(v as $target)),
                    Self::Integer(IntegerValue::U128(v)) => output.store_value(&(v as $target)),
                    Self::Integer(IntegerValue::ISize(v)) => output.store_value(&(v as $target)),
                    Self::Integer(IntegerValue::USize(v)) => output.store_value(&(v as $target)),
                    Self::F32(v) => output.store_value(&(v as $target)),
                    Self::F64(v) => output.store_value(&(v as $target)),
                }
            };
        }

        match type_ {
            IntegerType::I8 => store_as!(i8),
            IntegerType::I16 => store_as!(i16),
            IntegerType::I32 => store_as!(i32),
            IntegerType::I64 => store_as!(i64),
            IntegerType::I128 => store_as!(i128),
            IntegerType::U8 => store_as!(u8),
            IntegerType::U16 => store_as!(u16),
            IntegerType::U32 => store_as!(u32),
            IntegerType::U64 => store_as!(u64),
            IntegerType::U128 => store_as!(u128),
            IntegerType::ISize => store_as!(isize),
            IntegerType::USize => store_as!(usize),
        }
    }

    fn to_f32(self) -> f32 {
        match self {
            Self::Integer(value) => integer_as!(value, f32),
            Self::F32(value) => value,
            Self::F64(value) => value as f32,
        }
    }

    fn to_f64(self) -> f64 {
        match self {
            Self::Integer(value) => integer_as!(value, f64),
            Self::F32(value) => value.into(),
            Self::F64(value) => value,
        }
    }
}

fn load_integer(source: &MemoryRef, type_: IntegerType) -> Result<IntegerValue> {
    let value = match type_ {
        IntegerType::I8 => IntegerValue::I8(source.load_value()?),
        IntegerType::I16 => IntegerValue::I16(source.load_value()?),
        IntegerType::I32 => IntegerValue::I32(source.load_value()?),
        IntegerType::I64 => IntegerValue::I64(source.load_value()?),
        IntegerType::I128 => IntegerValue::I128(source.load_value()?),
        IntegerType::U8 => IntegerValue::U8(source.load_value()?),
        IntegerType::U16 => IntegerValue::U16(source.load_value()?),
        IntegerType::U32 => IntegerValue::U32(source.load_value()?),
        IntegerType::U64 => IntegerValue::U64(source.load_value()?),
        IntegerType::U128 => IntegerValue::U128(source.load_value()?),
        IntegerType::ISize => IntegerValue::ISize(source.load_value()?),
        IntegerType::USize => IntegerValue::USize(source.load_value()?),
    };
    Ok(value)
}
