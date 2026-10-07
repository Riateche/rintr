use {
    crate::{
        Context, Error, ErrorId, ErrorLevel, Result, WithErrSpan, bail,
        builtins::{BuiltinFunctionInput, override_fn},
        context::InterpreterContext,
        ensure,
        execution::{MemoryLoad, MemoryRef, MemoryStore, call_function},
        type_::{IntegerType, Type, load_pointee},
    },
    itertools::Itertools,
};

pub fn override_intrinsics(context: &mut InterpreterContext, ub_checks: bool) -> Result<()> {
    override_fn(context, "core::intrinsics::size_of", |input| {
        input.ensure_arg_count(1, 0)?;
        let output = input.params[0]
            .as_type()
            .context(ErrorLevel::Detailed, "expected type parameter")
            .or_err_span(input.call_span)?
            .byte_size(input.context.definitions)
            .or_err_span(input.call_span)?;
        input.output_memory.store_and_clone(&output)
    })?;
    override_fn(context, "core::intrinsics::align_of", |input| {
        input.output_memory.store_and_clone::<usize>(&1)
    })?;
    // `core` reaches this through both of its gates: `check_language_ub` ends in
    // `&& intrinsics::ub_checks()`, and `check_library_ub` is a re-export of it. Left to its
    // own source the intrinsic falls back to a body of `{ true }`, so every precondition
    // check in `core` runs -- which a release build of the same code would not do.
    override_fn(context, "core::intrinsics::ub_checks", move |input| {
        input.output_memory.store_and_clone::<bool>(&ub_checks)
    })?;
    override_fn(context, "core::intrinsics::ctpop", ctpop)?;
    override_fn(context, "core::intrinsics::unchecked_sub", unchecked_sub)?;
    override_fn(
        context,
        "core::intrinsics::const_eval_select",
        const_eval_select,
    )?;
    override_fn(
        context,
        "core::intrinsics::aggregate_raw_ptr",
        aggregate_raw_ptr,
    )?;
    override_fn(context, "core::ptr::drop_in_place", drop_in_place)?;
    override_fn(context, "core::intrinsics::transmute", transmute)?;
    override_fn(context, "core::intrinsics::transmute_unchecked", transmute)?;
    Ok(())
}

fn ctpop(input: BuiltinFunctionInput<'_, '_, '_>) -> Result<MemoryRef> {
    input.ensure_arg_count(1, 1)?;
    let type_ = &input.params[0];
    let type_ = type_
        .as_type()
        .context(ErrorLevel::Detailed, "expected type parameter")
        .or_err_span(input.call_span)?;
    let type_ = type_
        .as_numeric()
        .and_then(|t| t.as_integer())
        .ok_or_else(|| {
            Error::new(
                ErrorId::InvalidMonomorphization,
                input.call_span,
                format!(
                    "invalid monomorphization of `ctpop` intrinsic: \
                    expected basic integer type, found {}",
                    type_.description_for_error()
                ),
                "invalid generic argument",
                input.context.error_level,
            )
        })?;

    let arg1 = &input.arguments[0];

    let output: u32 = match type_ {
        IntegerType::I8 => arg1.value.load_value::<i8>()?.count_ones(),
        IntegerType::I16 => arg1.value.load_value::<i16>()?.count_ones(),
        IntegerType::I32 => arg1.value.load_value::<i32>()?.count_ones(),
        IntegerType::I64 => arg1.value.load_value::<i64>()?.count_ones(),
        IntegerType::I128 => arg1.value.load_value::<i128>()?.count_ones(),
        IntegerType::U8 => arg1.value.load_value::<u8>()?.count_ones(),
        IntegerType::U16 => arg1.value.load_value::<u16>()?.count_ones(),
        IntegerType::U32 => arg1.value.load_value::<u32>()?.count_ones(),
        IntegerType::U64 => arg1.value.load_value::<u64>()?.count_ones(),
        IntegerType::U128 => arg1.value.load_value::<u128>()?.count_ones(),
        IntegerType::ISize => arg1.value.load_value::<isize>()?.count_ones(),
        IntegerType::USize => arg1.value.load_value::<usize>()?.count_ones(),
    };

    input.output_memory.store_and_clone(&output)
}

fn const_eval_select(input: BuiltinFunctionInput<'_, '_, '_>) -> Result<MemoryRef> {
    input.ensure_arg_count(4, 3)?;
    let args_type = input.params[0]
        .as_type()
        .context(ErrorLevel::Detailed, "expected type parameter")
        .or_err_span(input.call_span)?
        .as_tuple()
        .context(
            ErrorLevel::Detailed,
            "invalid argument type: args is not tuple",
        )?;
    let args = &input.arguments[0].value;
    let _called_in_const = &input.arguments[1];
    let called_at_rt = &input.arguments[2].value;

    let args_layout = Type::Tuple(args_type.clone())
        .memory_layout(input.context.definitions)
        .or_err_span(input.call_span)?;
    let fields_layout = args_layout
        .kind
        .as_struct_or_tuple()
        .context(ErrorLevel::Detailed, "tuple memory layout kind mismatch")?;
    let mut split_args = Vec::with_capacity(fields_layout.fields.len());
    for field in &fields_layout.fields {
        let size = field.layout.size.context(
            ErrorLevel::Detailed,
            "unsized argument to const_eval_select",
        )?;
        split_args.push(args.slice(field.offset..field.offset + size)?);
    }

    let called_at_rt = called_at_rt.load_fn(input.context.memory())?;
    ensure!(
        split_args.len() == called_at_rt.fn_type().arguments().len(),
        Error::new(
            ErrorId::InvalidNumberOfArguments,
            input.call_span,
            "const_eval_select arg count mismatch",
            "wrong number of arguments",
            ErrorLevel::Detailed,
        )
    );

    let args_span = input.arguments[0].span.clone();
    call_function(
        input.context,
        &called_at_rt,
        split_args
            .into_iter()
            .map(|value| (args_span.clone(), value))
            .collect(),
        input.output_memory,
        input.call_span,
    )
}

/// `aggregate_raw_ptr(data, meta)` intrinsic: assemble a pointer from its parts.
///
/// A pointer is its address followed by its metadata, so the two arguments laid end to end
/// already are the result: nothing for a thin pointer, whose `Metadata = ()` occupies no
/// bytes, and the element count for a pointer to a slice. This is what makes
/// `ptr::from_raw_parts` and `slice_from_raw_parts` work; `rustc` lowers it to a cast.
fn aggregate_raw_ptr(input: BuiltinFunctionInput<'_, '_, '_>) -> Result<MemoryRef> {
    input.ensure_arg_count(3, 2)?;
    let values = input
        .arguments
        .iter()
        .map(|argument| argument.value.clone())
        .collect_vec();
    let expected_size = values.iter().map(MemoryRef::len).sum::<usize>();
    if input.output_memory.len() != expected_size {
        bail!(Error::new(
            ErrorId::InvalidMonomorphization,
            input.call_span,
            format!(
                "invalid monomorphization of `aggregate_raw_ptr` intrinsic: \
                 a pointer of {} bytes cannot be assembled from {expected_size} bytes",
                input.output_memory.len(),
            ),
            "size mismatch",
            ErrorLevel::Detailed,
        ));
    }
    input.output_memory.set_from_multiple(&values)?;
    Ok(input.output_memory.clone())
}

/// `drop_in_place(to_drop)`: run the necessary drop actions for the value the pointer points at.
///
/// `core` declares it as a function that calls itself, so we have to override it.
fn drop_in_place(input: BuiltinFunctionInput<'_, '_, '_>) -> Result<MemoryRef> {
    input.ensure_arg_count(1, 1)?;
    let target = input.params[0]
        .as_type()
        .context(ErrorLevel::Detailed, "expected type parameter")
        .or_err_span(input.call_span)?;
    // A pointer to a slice is wide, and following it yields the `[T; n]`,
    // which is what makes dropping the elements of a slice possible.
    let (memory, target) =
        load_pointee(&input.arguments[0].value, target, input.context.definitions)
            .or_err_span(input.call_span)?;
    input
        .context
        .call_drop_code(&memory, &target, input.call_span)?;
    Ok(input.output_memory.clone())
}

fn transmute(input: BuiltinFunctionInput<'_, '_, '_>) -> Result<MemoryRef> {
    input.ensure_arg_count(2, 1)?;
    let src_type = &input.params[0];
    let dst_type = &input.params[1];
    let src_type = src_type
        .as_type()
        .context(ErrorLevel::Detailed, "expected type parameter")
        .or_err_span(input.call_span)?;
    let dst_type = dst_type
        .as_type()
        .context(ErrorLevel::Detailed, "expected type parameter")
        .or_err_span(input.call_span)?;
    let src_size = src_type
        .byte_size(input.context.definitions)
        .or_err_span(input.call_span)?;
    let dst_size = dst_type
        .byte_size(input.context.definitions)
        .or_err_span(input.call_span)?;
    if src_size != dst_size {
        bail!(Error::new(
            ErrorId::InvalidMonomorphization,
            input.call_span,
            format!(
                "invalid transmute from `{src_type}` ({src_size} bytes) \
                 to `{dst_type}` ({dst_size} bytes)"
            ),
            "size mismatch",
            ErrorLevel::Detailed,
        ));
    }
    let arg = &input.arguments[0].value;
    input.output_memory.set_from(arg)?;
    Ok(input.output_memory.clone())
}

fn unchecked_sub(input: BuiltinFunctionInput<'_, '_, '_>) -> Result<MemoryRef> {
    input.ensure_arg_count(1, 2)?;
    let type_ = &input.params[0];
    let type_ = type_
        .as_type()
        .context(ErrorLevel::Detailed, "expected type parameter")
        .or_err_span(input.call_span)?;
    let type_ = type_
        .as_numeric()
        .and_then(|t| t.as_integer())
        .ok_or_else(|| {
            Error::new(
                ErrorId::InvalidMonomorphization,
                input.call_span,
                format!(
                    "invalid monomorphization of `unchecked_sub` intrinsic: \
                    expected basic integer type, found {}",
                    type_.description_for_error()
                ),
                "invalid generic argument",
                input.context.error_level,
            )
        })?;

    let arg1 = &input.arguments[0].value;
    let arg2 = &input.arguments[1].value;

    fn unchecked_sub_impl<T: MemoryLoad + MemoryStore + Copy>(
        arg1: &MemoryRef,
        arg2: &MemoryRef,
        checked: impl Fn(T, T) -> Option<T>,
        output_memory: &MemoryRef,
    ) -> Result<MemoryRef> {
        let arg1 = arg1.load_value::<T>()?;
        let arg2 = arg2.load_value::<T>()?;
        let output = checked(arg1, arg2).context(
            ErrorLevel::Detailed,
            "overflow in `unchecked_sub` intrinsic",
        )?;
        output_memory.store_and_clone(&output)
    }

    match type_ {
        IntegerType::I8 => {
            unchecked_sub_impl::<i8>(arg1, arg2, i8::checked_sub, input.output_memory)
        }
        IntegerType::I16 => {
            unchecked_sub_impl::<i16>(arg1, arg2, i16::checked_sub, input.output_memory)
        }
        IntegerType::I32 => {
            unchecked_sub_impl::<i32>(arg1, arg2, i32::checked_sub, input.output_memory)
        }
        IntegerType::I64 => {
            unchecked_sub_impl::<i64>(arg1, arg2, i64::checked_sub, input.output_memory)
        }
        IntegerType::I128 => {
            unchecked_sub_impl::<i128>(arg1, arg2, i128::checked_sub, input.output_memory)
        }
        IntegerType::U8 => {
            unchecked_sub_impl::<u8>(arg1, arg2, u8::checked_sub, input.output_memory)
        }
        IntegerType::U16 => {
            unchecked_sub_impl::<u16>(arg1, arg2, u16::checked_sub, input.output_memory)
        }
        IntegerType::U32 => {
            unchecked_sub_impl::<u32>(arg1, arg2, u32::checked_sub, input.output_memory)
        }
        IntegerType::U64 => {
            unchecked_sub_impl::<u64>(arg1, arg2, u64::checked_sub, input.output_memory)
        }
        IntegerType::U128 => {
            unchecked_sub_impl::<u128>(arg1, arg2, u128::checked_sub, input.output_memory)
        }
        IntegerType::ISize => {
            unchecked_sub_impl::<isize>(arg1, arg2, isize::checked_sub, input.output_memory)
        }
        IntegerType::USize => {
            unchecked_sub_impl::<usize>(arg1, arg2, usize::checked_sub, input.output_memory)
        }
    }
}
