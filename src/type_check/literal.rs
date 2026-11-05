use {
    crate::{
        bail,
        definitions::{ConstParameterValue, SubstitutionContext},
        error::{Error, ErrorId, ErrorLevel, Result, unsupported},
        execution::{ExecutionContext, MemoryRef, MemoryStore, OwnedMemoryBuffer},
        type_::{ArrayType, FloatType, IntegerType, NumericType, Type},
        type_check::context::AnalysisContext,
    },
    quote::ToTokens,
    serde::{Deserialize, Serialize},
    std::{fmt::Display, str::FromStr, sync::Arc},
    syn::spanned::Spanned,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Literal {
    pub type_: Type,
    pub syn_repr: syn::Lit,
}

impl Literal {
    pub fn new(syn_repr: syn::Lit, context: &mut AnalysisContext<'_>) -> Result<Self> {
        let type_ = match &syn_repr {
            syn::Lit::Str(_) => Type::new_ref(Type::Str),
            // Unlike a `str` literal, a byte string has a sized type: `&'static [u8; N]`.
            syn::Lit::ByteStr(literal) => Type::new_ref(
                ArrayType::new(
                    Type::U8,
                    ConstParameterValue::from_usize(literal.value().len()),
                )
                .into(),
            ),
            syn::Lit::CStr(_) => {
                bail!(unsupported(&syn_repr, "literal", context.error_level))
            }
            syn::Lit::Byte(_) => Type::Numeric(NumericType::Integer(IntegerType::U8)),
            syn::Lit::Char(_) => Type::CHAR,
            syn::Lit::Int(literal) => match literal.suffix() {
                "i8" => Type::Numeric(NumericType::Integer(IntegerType::I8)),
                "i16" => Type::Numeric(NumericType::Integer(IntegerType::I16)),
                "i32" => Type::Numeric(NumericType::Integer(IntegerType::I32)),
                "i64" => Type::Numeric(NumericType::Integer(IntegerType::I64)),
                "i128" => Type::Numeric(NumericType::Integer(IntegerType::I128)),
                "isize" => Type::Numeric(NumericType::Integer(IntegerType::ISize)),
                "u8" => Type::Numeric(NumericType::Integer(IntegerType::U8)),
                "u16" => Type::Numeric(NumericType::Integer(IntegerType::U16)),
                "u32" => Type::Numeric(NumericType::Integer(IntegerType::U32)),
                "u64" => Type::Numeric(NumericType::Integer(IntegerType::U64)),
                "u128" => Type::Numeric(NumericType::Integer(IntegerType::U128)),
                "usize" => Type::Numeric(NumericType::Integer(IntegerType::USize)),
                "" => Type::Numeric(NumericType::UnknownInteger(context.create_unknown_type())),
                unknown => bail!(Error::new(
                    ErrorId::InvalidLiteralSuffix,
                    &literal,
                    format!("invalid suffix `{unknown}` for number literal"),
                    "invalid suffix",
                    context.error_level,
                )),
            },
            syn::Lit::Float(literal) => match literal.suffix() {
                "f16" => Type::Numeric(NumericType::Float(FloatType::F16)),
                "f32" => Type::Numeric(NumericType::Float(FloatType::F32)),
                "f64" => Type::Numeric(NumericType::Float(FloatType::F64)),
                "f128" => Type::Numeric(NumericType::Float(FloatType::F128)),
                "" => Type::Numeric(NumericType::UnknownFloat(context.create_unknown_type())),
                unknown => bail!(Error::new(
                    ErrorId::InvalidLiteralSuffix,
                    &literal,
                    format!("invalid suffix `{unknown}` for number literal"),
                    "invalid suffix",
                    context.error_level,
                )),
            },
            syn::Lit::Bool(_) => Type::BOOL,
            syn::Lit::Verbatim(_) | _ => {
                bail!(unsupported(&syn_repr, "literal", context.error_level))
            }
        };
        Ok(Self { type_, syn_repr })
    }

    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        Ok(Self {
            type_: self.type_.substitute_params(context)?,
            syn_repr: self.syn_repr.clone(),
        })
    }

    /// Build the value this literal denotes.
    ///
    /// The type was settled during analysis, so unlike the old executor this never has
    /// to guess what an unsuffixed literal means.
    pub fn value(
        &self,
        output_memory: &MemoryRef,
        context: &mut ExecutionContext<'_, '_>,
    ) -> Result<MemoryRef> {
        fn parse<T>(
            literal: &impl LitBase10,
            output_memory: &MemoryRef,
            error_level: ErrorLevel,
        ) -> Result<MemoryRef>
        where
            T: FromStr + MemoryStore,
            <T as FromStr>::Err: Display,
        {
            let value: T = literal.base10_parse().map_err(|error| {
                Error::new(
                    ErrorId::InvalidLiteral,
                    literal.spanned(),
                    error.to_string(),
                    "parse error",
                    error_level,
                )
            })?;
            output_memory.store_and_clone(&value)
        }

        let error_level = context.error_level;
        match (&self.type_, &self.syn_repr) {
            (Type::Numeric(NumericType::Integer(type_)), syn::Lit::Int(literal)) => match type_ {
                IntegerType::I8 => parse::<i8>(literal, output_memory, error_level),
                IntegerType::I16 => parse::<i16>(literal, output_memory, error_level),
                IntegerType::I32 => parse::<i32>(literal, output_memory, error_level),
                IntegerType::I64 => parse::<i64>(literal, output_memory, error_level),
                IntegerType::I128 => parse::<i128>(literal, output_memory, error_level),
                IntegerType::ISize => parse::<isize>(literal, output_memory, error_level),
                IntegerType::U8 => parse::<u8>(literal, output_memory, error_level),
                IntegerType::U16 => parse::<u16>(literal, output_memory, error_level),
                IntegerType::U32 => parse::<u32>(literal, output_memory, error_level),
                IntegerType::U64 => parse::<u64>(literal, output_memory, error_level),
                IntegerType::U128 => parse::<u128>(literal, output_memory, error_level),
                IntegerType::USize => parse::<usize>(literal, output_memory, error_level),
            },
            (Type::Numeric(NumericType::Float(type_)), syn::Lit::Float(literal)) => match type_ {
                FloatType::F32 => parse::<f32>(literal, output_memory, error_level),
                FloatType::F64 => parse::<f64>(literal, output_memory, error_level),
                FloatType::F16 | FloatType::F128 => {
                    bail!(unsupported(literal, "unstable float type", error_level))
                }
            },
            (Type::Numeric(NumericType::Integer(IntegerType::U8)), syn::Lit::Byte(literal)) => {
                output_memory.store_and_clone(&literal.value())
            }
            (Type::Numeric(NumericType::Char), syn::Lit::Char(literal)) => {
                output_memory.store_and_clone(&literal.value())
            }
            (Type::Numeric(NumericType::Bool), syn::Lit::Bool(literal)) => {
                output_memory.store_and_clone(&literal.value())
            }
            (Type::Ref(ref_type), syn::Lit::Str(literal))
                if !ref_type.is_mutable() && ref_type.target() == &Type::Str =>
            {
                let value = literal.value();
                let static_buffer = byte_literal_buffer(value.as_bytes(), context)?;
                output_memory
                    .slice(..size_of::<usize>())?
                    .store_value(&static_buffer.buffer().range().start)?;
                output_memory
                    .slice(size_of::<usize>()..)?
                    .store_value(&value.len())?;
                Ok(output_memory.clone())
            }
            (Type::Ref(ref_type), syn::Lit::ByteStr(literal))
                if !ref_type.is_mutable()
                    && ref_type
                        .target()
                        .as_array()
                        .is_some_and(|array| array.item() == &Type::U8) =>
            {
                // The length is in the type, so the reference is just the address.
                let static_buffer = byte_literal_buffer(&literal.value(), context)?;
                output_memory.store_and_clone(&static_buffer.buffer().range().start)
            }
            _ => bail!(Error::new(
                ErrorId::Internal,
                &self.syn_repr,
                format!(
                    "literal `{}` does not match type `{}`",
                    self.syn_repr.to_token_stream(),
                    self.type_
                ),
                "type mismatch",
                error_level,
            )),
        }
    }
}

/// The memory holding the bytes of a string or byte string literal.
///
/// Kept for the life of the interpreter, as a `'static` reference to it requires, and shared
/// by every literal with the same bytes: they are immutable, so nothing can tell them apart.
fn byte_literal_buffer(
    bytes: &[u8],
    context: &ExecutionContext<'_, '_>,
) -> Result<Arc<OwnedMemoryBuffer>> {
    context
        .definitions
        .instantiations
        .byte_literals
        .get_or_compute(bytes, context.error_level, || {
            let buffer = context.memory().allocate_buffer(bytes.len(), 1)?;
            buffer.as_ref().set_from_slice(bytes)?;
            Ok(Arc::new(buffer))
        })
}

/// Lets [`Literal::value`] parse `LitInt` and `LitFloat` through one code path.
trait LitBase10 {
    fn base10_parse<T>(&self) -> std::result::Result<T, syn::Error>
    where
        T: FromStr,
        <T as FromStr>::Err: Display;

    fn spanned(&self) -> &impl Spanned;
}

impl LitBase10 for syn::LitInt {
    fn base10_parse<T>(&self) -> std::result::Result<T, syn::Error>
    where
        T: FromStr,
        <T as FromStr>::Err: Display,
    {
        self.base10_parse()
    }

    fn spanned(&self) -> &impl Spanned {
        self
    }
}

impl LitBase10 for syn::LitFloat {
    fn base10_parse<T>(&self) -> std::result::Result<T, syn::Error>
    where
        T: FromStr,
        <T as FromStr>::Err: Display,
    {
        self.base10_parse()
    }

    fn spanned(&self) -> &impl Spanned {
        self
    }
}
