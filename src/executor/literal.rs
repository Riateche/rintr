use {
    crate::{
        error::{Error, ErrorId, ErrorLevel, unsupported},
        type_::{FloatType, IntegerType, NumericType, Type, TypeHint},
        value::{Value, ValueBox},
    },
    anyhow::bail,
    std::{fmt::Display, str::FromStr},
    syn::ExprLit,
};

fn handle_int_literal<T>(lit_int: &syn::LitInt, error_level: ErrorLevel) -> anyhow::Result<ValueBox>
where
    T: FromStr + Value + Display + Clone + 'static,
    <T as FromStr>::Err: Display,
{
    let v: T = lit_int.base10_parse().map_err(|error| {
        Error::new(
            ErrorId::InvalidLiteral,
            lit_int,
            error.to_string(),
            "parse error",
            error_level,
        )
    })?;
    Ok(ValueBox::new(v))
}

fn handle_float_literal<T>(
    lit_float: &syn::LitFloat,
    error_level: ErrorLevel,
) -> anyhow::Result<ValueBox>
where
    T: FromStr + Value + Display + Clone + 'static,
    <T as FromStr>::Err: Display,
{
    let v: T = lit_float.base10_parse().map_err(|error| {
        Error::new(
            ErrorId::InvalidLiteral,
            lit_float,
            error.to_string(),
            "parse error",
            error_level,
        )
    })?;
    Ok(ValueBox::new(v))
}

pub fn handle_literal_expression(
    expr: &ExprLit,
    type_hint: &TypeHint,
    error_level: ErrorLevel,
) -> anyhow::Result<ValueBox> {
    match &expr.lit {
        syn::Lit::Str(lit_str) => Err(unsupported(lit_str, "string literal", error_level).into()),
        syn::Lit::ByteStr(lit_byte_str) => {
            Err(unsupported(lit_byte_str, "byte-string literal", error_level).into())
        }
        syn::Lit::CStr(lit_cstr) => {
            Err(unsupported(lit_cstr, "C string literal", error_level).into())
        }
        syn::Lit::Byte(lit_byte) => Err(unsupported(lit_byte, "byte literal", error_level).into()),
        syn::Lit::Char(lit_char) => Ok(ValueBox::new(lit_char.value())),
        syn::Lit::Int(lit_int) => match lit_int.suffix() {
            "i8" => handle_int_literal::<i8>(lit_int, error_level),
            "i16" => handle_int_literal::<i16>(lit_int, error_level),
            "i32" => handle_int_literal::<i32>(lit_int, error_level),
            "i64" => handle_int_literal::<i64>(lit_int, error_level),
            "i128" => handle_int_literal::<i128>(lit_int, error_level),
            "isize" => handle_int_literal::<isize>(lit_int, error_level),
            "u8" => handle_int_literal::<u8>(lit_int, error_level),
            "u16" => handle_int_literal::<u16>(lit_int, error_level),
            "u32" => handle_int_literal::<u32>(lit_int, error_level),
            "u64" => handle_int_literal::<u64>(lit_int, error_level),
            "u128" => handle_int_literal::<u128>(lit_int, error_level),
            "usize" => handle_int_literal::<usize>(lit_int, error_level),
            "" => match type_hint {
                TypeHint::Exact(type_) | TypeHint::Likely(type_) => match type_ {
                    Type::Numeric(NumericType::Integer(type_)) => match type_ {
                        IntegerType::I8 => handle_int_literal::<i8>(lit_int, error_level),
                        IntegerType::I16 => handle_int_literal::<i16>(lit_int, error_level),
                        IntegerType::I32 => handle_int_literal::<i32>(lit_int, error_level),
                        IntegerType::I64 => handle_int_literal::<i64>(lit_int, error_level),
                        IntegerType::I128 => handle_int_literal::<i128>(lit_int, error_level),
                        IntegerType::U8 => handle_int_literal::<u8>(lit_int, error_level),
                        IntegerType::U16 => handle_int_literal::<u16>(lit_int, error_level),
                        IntegerType::U32 => handle_int_literal::<u32>(lit_int, error_level),
                        IntegerType::U64 => handle_int_literal::<u64>(lit_int, error_level),
                        IntegerType::U128 => handle_int_literal::<u128>(lit_int, error_level),
                        IntegerType::ISize => handle_int_literal::<isize>(lit_int, error_level),
                        IntegerType::USize => handle_int_literal::<usize>(lit_int, error_level),
                    },
                    _ => handle_int_literal::<i32>(lit_int, error_level),
                },
                TypeHint::Infer => handle_int_literal::<i32>(lit_int, error_level),
            },
            unknown => Err(Error::new(
                ErrorId::InvalidLiteralSuffix,
                lit_int,
                format!("invalid suffix `{unknown}` for number literal"),
                "invalid suffix",
                error_level,
            )
            .into()),
        },
        syn::Lit::Float(lit_float) => match lit_float.suffix() {
            "f32" => handle_float_literal::<f32>(lit_float, error_level),
            "f64" => handle_float_literal::<f64>(lit_float, error_level),
            "" => match type_hint {
                TypeHint::Exact(type_) | TypeHint::Likely(type_) => match type_ {
                    Type::Numeric(NumericType::Float(type_)) => match type_ {
                        FloatType::F32 => handle_float_literal::<f32>(lit_float, error_level),
                        FloatType::F64 => handle_float_literal::<f64>(lit_float, error_level),
                        FloatType::F16 | FloatType::F128 => {
                            bail!(unsupported(lit_float, "unstable float type", error_level));
                        }
                    },
                    _ => handle_float_literal::<f64>(lit_float, error_level),
                },
                TypeHint::Infer => handle_float_literal::<f64>(lit_float, error_level),
            },
            unknown => Err(Error::new(
                ErrorId::InvalidLiteralSuffix,
                lit_float,
                format!("invalid suffix `{unknown}` for number literal"),
                "invalid suffix",
                error_level,
            )
            .into()),
        },
        syn::Lit::Bool(lit_bool) => Ok(ValueBox::new(lit_bool.value)),
        syn::Lit::Verbatim(literal) => {
            Err(unsupported(literal, "verbatim literal", error_level).into())
        }
        other => Err(unsupported(other, "literal kind", error_level).into()),
    }
}
