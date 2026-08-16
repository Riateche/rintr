use {
    crate::{
        ScopePath, bail,
        error::{Context, Error, ErrorId, ErrorLevel, Result},
        executor::{
            ExecutionContext, ExpressionOutput, execute_expression,
            syn_type_to_type_with_binding_frames,
        },
        name_resolver::PathContext,
        pass_control_flow,
        type_::{IntegerType, Type, TypeHint},
        value::ValueBox,
    },
    proc_macro2::Span,
    syn::spanned::Spanned,
};

pub fn execute_cast_expression(
    mut context: ExecutionContext<'_, '_>,
    scope_path: &ScopePath,
    expr: &syn::ExprCast,
    _type_hint: &TypeHint,
) -> Result<ExpressionOutput> {
    // TODO: if `expr.ty` is not fully specified, use both `expr.ty` and `type_hint`
    // to derive destination type.
    let destination_type = syn_type_to_type_with_binding_frames(
        context.interpreter,
        scope_path,
        &expr.ty,
        Some(&*context.binding_frames),
        PathContext::Expression,
        context.error_level,
    )?;

    let source = pass_control_flow!(execute_expression(
        context.reborrow(),
        scope_path,
        &expr.expr,
        &TypeHint::Infer
    )?);

    cast_value(&source, &destination_type, expr, context.error_level).map(ExpressionOutput::Value)
}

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
}
