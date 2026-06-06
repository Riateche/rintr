use {
    crate::{
        error::{Error, ErrorId, unsupported},
        value::{Value, ValueBox},
    },
    std::{fmt::Display, str::FromStr},
    syn::ExprLit,
};

fn handle_int_literal<T>(lit_int: &syn::LitInt) -> anyhow::Result<ValueBox>
where
    T: FromStr + Value + Display + Clone + 'static,
    <T as FromStr>::Err: Display,
{
    let v: T = lit_int.base10_parse().map_err(|error| {
        Error::single(
            ErrorId::InvalidLiteral,
            lit_int,
            error.to_string(),
            "parse error".into(),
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
        Error::single(
            ErrorId::InvalidLiteral,
            lit_float,
            error.to_string(),
            "parse error".into(),
        )
    })?;
    Ok(ValueBox::new(v))
}

pub fn handle_literal_expression(expr: &ExprLit) -> anyhow::Result<ValueBox> {
    match &expr.lit {
        syn::Lit::Str(lit_str) => Err(unsupported(lit_str, "string literal").into()),
        syn::Lit::ByteStr(lit_byte_str) => {
            Err(unsupported(lit_byte_str, "byte-string literal").into())
        }
        syn::Lit::CStr(lit_cstr) => Err(unsupported(lit_cstr, "C string literal").into()),
        syn::Lit::Byte(lit_byte) => Err(unsupported(lit_byte, "byte literal").into()),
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
            unknown => Err(unsupported(lit_int, &format!("literal suffix `{unknown}`")).into()),
        },
        syn::Lit::Float(lit_float) => match lit_float.suffix() {
            "f32" => handle_float_literal::<f32>(lit_float),
            "f64" => handle_float_literal::<f64>(lit_float),
            unknown => Err(unsupported(lit_float, &format!("literal suffix `{unknown}`")).into()),
        },
        syn::Lit::Bool(lit_bool) => Ok(ValueBox::new(lit_bool.value)),
        syn::Lit::Verbatim(literal) => Err(unsupported(literal, "verbatim literal").into()),
        other => Err(unsupported(other, "literal kind").into()),
    }
}
