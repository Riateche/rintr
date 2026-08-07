use {
    crate::{
        error::{Error, ErrorId, unsupported_with_detailed_level},
        type_::{FloatType, IntegerType, NumericType, Type, TypeHint},
        value::{Value, ValueBox},
    },
    anyhow::bail,
    std::{fmt::Display, str::FromStr},
    syn::ExprLit,
};

fn handle_int_literal<T>(lit_int: &syn::LitInt) -> anyhow::Result<ValueBox>
where
    T: FromStr + Value + Display + Clone + 'static,
    <T as FromStr>::Err: Display,
{
    let v: T = lit_int.base10_parse().map_err(|error| {
        Error::new_with_detailed_level(
            ErrorId::InvalidLiteral,
            lit_int,
            error.to_string(),
            "parse error",
        )
    })?;
    Ok(ValueBox::new(v))
}

fn handle_float_literal<T>(lit_float: &syn::LitFloat) -> anyhow::Result<ValueBox>
where
    T: FromStr + Value + Display + Clone + 'static,
    <T as FromStr>::Err: Display,
{
    let v: T = lit_float.base10_parse().map_err(|error| {
        Error::new_with_detailed_level(
            ErrorId::InvalidLiteral,
            lit_float,
            error.to_string(),
            "parse error",
        )
    })?;
    Ok(ValueBox::new(v))
}

pub fn handle_literal_expression(expr: &ExprLit, type_hint: &TypeHint) -> anyhow::Result<ValueBox> {
    match &expr.lit {
        syn::Lit::Str(lit_str) => {
            Err(unsupported_with_detailed_level(lit_str, "string literal").into())
        }
        syn::Lit::ByteStr(lit_byte_str) => {
            Err(unsupported_with_detailed_level(lit_byte_str, "byte-string literal").into())
        }
        syn::Lit::CStr(lit_cstr) => {
            Err(unsupported_with_detailed_level(lit_cstr, "C string literal").into())
        }
        syn::Lit::Byte(lit_byte) => {
            Err(unsupported_with_detailed_level(lit_byte, "byte literal").into())
        }
        syn::Lit::Char(lit_char) => Ok(ValueBox::new(lit_char.value())),
        syn::Lit::Int(lit_int) => match lit_int.suffix() {
            "i8" => handle_int_literal::<i8>(lit_int),
            "i16" => handle_int_literal::<i16>(lit_int),
            "i32" => handle_int_literal::<i32>(lit_int),
            "i64" => handle_int_literal::<i64>(lit_int),
            "i128" => handle_int_literal::<i128>(lit_int),
            "isize" => handle_int_literal::<isize>(lit_int),
            "u8" => handle_int_literal::<u8>(lit_int),
            "u16" => handle_int_literal::<u16>(lit_int),
            "u32" => handle_int_literal::<u32>(lit_int),
            "u64" => handle_int_literal::<u64>(lit_int),
            "u128" => handle_int_literal::<u128>(lit_int),
            "usize" => handle_int_literal::<usize>(lit_int),
            "" => match type_hint {
                TypeHint::Exact(type_) | TypeHint::Likely(type_) => match type_ {
                    Type::Numeric(NumericType::Integer(type_)) => match type_ {
                        IntegerType::I8 => handle_int_literal::<i8>(lit_int),
                        IntegerType::I16 => handle_int_literal::<i16>(lit_int),
                        IntegerType::I32 => handle_int_literal::<i32>(lit_int),
                        IntegerType::I64 => handle_int_literal::<i64>(lit_int),
                        IntegerType::I128 => handle_int_literal::<i128>(lit_int),
                        IntegerType::U8 => handle_int_literal::<u8>(lit_int),
                        IntegerType::U16 => handle_int_literal::<u16>(lit_int),
                        IntegerType::U32 => handle_int_literal::<u32>(lit_int),
                        IntegerType::U64 => handle_int_literal::<u64>(lit_int),
                        IntegerType::U128 => handle_int_literal::<u128>(lit_int),
                        IntegerType::ISize => handle_int_literal::<isize>(lit_int),
                        IntegerType::USize => handle_int_literal::<usize>(lit_int),
                    },
                    _ => handle_int_literal::<i32>(lit_int),
                },
                TypeHint::Infer => handle_int_literal::<i32>(lit_int),
            },
            unknown => Err(Error::new_with_detailed_level(
                ErrorId::InvalidLiteralSuffix,
                lit_int,
                format!("invalid suffix `{unknown}` for number literal"),
                "invalid suffix",
            )
            .into()),
        },
        syn::Lit::Float(lit_float) => match lit_float.suffix() {
            "f32" => handle_float_literal::<f32>(lit_float),
            "f64" => handle_float_literal::<f64>(lit_float),
            "" => match type_hint {
                TypeHint::Exact(type_) | TypeHint::Likely(type_) => match type_ {
                    Type::Numeric(NumericType::Float(type_)) => match type_ {
                        FloatType::F32 => handle_float_literal::<f32>(lit_float),
                        FloatType::F64 => handle_float_literal::<f64>(lit_float),
                        FloatType::F16 | FloatType::F128 => {
                            bail!(unsupported_with_detailed_level(
                                lit_float,
                                "unstable float type"
                            ));
                        }
                    },
                    _ => handle_float_literal::<f64>(lit_float),
                },
                TypeHint::Infer => handle_float_literal::<f64>(lit_float),
            },
            unknown => Err(Error::new_with_detailed_level(
                ErrorId::InvalidLiteralSuffix,
                lit_float,
                format!("invalid suffix `{unknown}` for number literal"),
                "invalid suffix",
            )
            .into()),
        },
        syn::Lit::Bool(lit_bool) => Ok(ValueBox::new(lit_bool.value)),
        syn::Lit::Verbatim(literal) => {
            Err(unsupported_with_detailed_level(literal, "verbatim literal").into())
        }
        other => Err(unsupported_with_detailed_level(other, "literal kind").into()),
    }
}
