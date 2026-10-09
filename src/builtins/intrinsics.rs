mod allocator;

use {
    crate::{
        Context, Error, ErrorId, ErrorLevel, Result, WithErrSpan, bail,
        builtins::{
            BuiltinFunctionInput, intrinsics::allocator::override_allocator_intrinsics, override_fn,
        },
        context::InterpreterContext,
        ensure,
        execution::{MemoryLoad, MemoryRef, MemoryStore, call_function},
        layout::MemoryLayout,
        packages::Definitions,
        type_::{IntegerType, TupleType, Type, load_pointee},
    },
    itertools::Itertools,
    std::sync::Arc,
};

pub fn override_intrinsics(context: &mut InterpreterContext, ub_checks: bool) -> Result<()> {
    override_allocator_intrinsics(context)?;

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
    let checked_add_fns = IntegerFns {
        i8: i8::checked_add,
        i16: i16::checked_add,
        i32: i32::checked_add,
        i64: i64::checked_add,
        i128: i128::checked_add,
        u8: u8::checked_add,
        u16: u16::checked_add,
        u32: u32::checked_add,
        u64: u64::checked_add,
        u128: u128::checked_add,
        isize: isize::checked_add,
        usize: usize::checked_add,
    };
    let checked_sub_fns = IntegerFns {
        i8: i8::checked_sub,
        i16: i16::checked_sub,
        i32: i32::checked_sub,
        i64: i64::checked_sub,
        i128: i128::checked_sub,
        u8: u8::checked_sub,
        u16: u16::checked_sub,
        u32: u32::checked_sub,
        u64: u64::checked_sub,
        u128: u128::checked_sub,
        isize: isize::checked_sub,
        usize: usize::checked_sub,
    };
    let checked_mul_fns = IntegerFns {
        i8: i8::checked_mul,
        i16: i16::checked_mul,
        i32: i32::checked_mul,
        i64: i64::checked_mul,
        i128: i128::checked_mul,
        u8: u8::checked_mul,
        u16: u16::checked_mul,
        u32: u32::checked_mul,
        u64: u64::checked_mul,
        u128: u128::checked_mul,
        isize: isize::checked_mul,
        usize: usize::checked_mul,
    };
    override_fn(context, "core::intrinsics::unchecked_add", move |input| {
        unchecked_binary_fn(input, &checked_add_fns, "unchecked_add")
    })?;
    override_fn(context, "core::intrinsics::unchecked_sub", move |input| {
        unchecked_binary_fn(input, &checked_sub_fns, "unchecked_sub")
    })?;
    override_fn(context, "core::intrinsics::unchecked_mul", move |input| {
        unchecked_binary_fn(input, &checked_mul_fns, "unchecked_mul")
    })?;

    let tuple_layouts = IntegerBoolTupleLayouts::new(context.definitions())?;
    let tuple_layouts2 = tuple_layouts.clone();
    let overflowing_add_fns = IntegerFns {
        i8: i8::overflowing_add,
        i16: i16::overflowing_add,
        i32: i32::overflowing_add,
        i64: i64::overflowing_add,
        i128: i128::overflowing_add,
        u8: u8::overflowing_add,
        u16: u16::overflowing_add,
        u32: u32::overflowing_add,
        u64: u64::overflowing_add,
        u128: u128::overflowing_add,
        isize: isize::overflowing_add,
        usize: usize::overflowing_add,
    };
    let overflowing_mul_fns = IntegerFns {
        i8: i8::overflowing_mul,
        i16: i16::overflowing_mul,
        i32: i32::overflowing_mul,
        i64: i64::overflowing_mul,
        i128: i128::overflowing_mul,
        u8: u8::overflowing_mul,
        u16: u16::overflowing_mul,
        u32: u32::overflowing_mul,
        u64: u64::overflowing_mul,
        u128: u128::overflowing_mul,
        isize: isize::overflowing_mul,
        usize: usize::overflowing_mul,
    };
    override_fn(
        context,
        "core::intrinsics::add_with_overflow",
        move |input| {
            op_with_overflow(
                input,
                &tuple_layouts,
                &overflowing_add_fns,
                "add_with_overflow",
            )
        },
    )?;
    override_fn(
        context,
        "core::intrinsics::mul_with_overflow",
        move |input| {
            op_with_overflow(
                input,
                &tuple_layouts2,
                &overflowing_mul_fns,
                "mul_with_overflow",
            )
        },
    )?;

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
    override_fn(context, "core::intrinsics::ptr_metadata", ptr_metadata)?;
    override_fn(context, "core::ptr::drop_in_place", drop_in_place)?;
    override_fn(context, "core::intrinsics::transmute", transmute)?;
    override_fn(context, "core::intrinsics::transmute_unchecked", transmute)?;
    override_fn(context, "core::intrinsics::offset", offset)?;
    override_fn(context, "core::intrinsics::write_via_move", write_via_move)?;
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

/// `ptr_metadata(ptr)` intrinsic: take a pointer apart and keep its metadata.
///
/// The inverse of [`aggregate_raw_ptr`]: the metadata follows the address in a pointer
/// value, so it is the tail of the argument -- nothing for a thin pointer, whose
/// `Metadata = ()` occupies no bytes, and the element count for a pointer to a slice.
fn ptr_metadata(input: BuiltinFunctionInput<'_, '_, '_>) -> Result<MemoryRef> {
    input.ensure_arg_count(2, 1)?;
    let pointer = &input.arguments[0].value;
    let metadata_size = input.output_memory.len();
    let Some(offset) = pointer.len().checked_sub(metadata_size) else {
        bail!(Error::new(
            ErrorId::InvalidMonomorphization,
            input.call_span,
            format!(
                "invalid monomorphization of `ptr_metadata` intrinsic: \
                 a pointer of {} bytes carries no metadata of {metadata_size} bytes",
                pointer.len(),
            ),
            "size mismatch",
            ErrorLevel::Detailed,
        ));
    };
    input.output_memory.set_from(&pointer.slice(offset..)?)?;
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

struct IntegerFns<I8, I16, I32, I64, I128, ISize, U8, U16, U32, U64, U128, USize> {
    i8: I8,
    i16: I16,
    i32: I32,
    i64: I64,
    i128: I128,
    u8: U8,
    u16: U16,
    u32: U32,
    u64: U64,
    u128: U128,
    isize: ISize,
    usize: USize,
}

#[allow(clippy::type_complexity, reason = "it's not that complex")]
fn unchecked_binary_fn<I8, I16, I32, I64, I128, ISize, U8, U16, U32, U64, U128, USize>(
    input: BuiltinFunctionInput<'_, '_, '_>,
    fns: &IntegerFns<I8, I16, I32, I64, I128, ISize, U8, U16, U32, U64, U128, USize>,
    name: &str,
) -> Result<MemoryRef>
where
    I8: Fn(i8, i8) -> Option<i8> + Copy,
    I16: Fn(i16, i16) -> Option<i16> + Copy,
    I32: Fn(i32, i32) -> Option<i32> + Copy,
    I64: Fn(i64, i64) -> Option<i64> + Copy,
    I128: Fn(i128, i128) -> Option<i128> + Copy,
    U8: Fn(u8, u8) -> Option<u8> + Copy,
    U16: Fn(u16, u16) -> Option<u16> + Copy,
    U32: Fn(u32, u32) -> Option<u32> + Copy,
    U64: Fn(u64, u64) -> Option<u64> + Copy,
    U128: Fn(u128, u128) -> Option<u128> + Copy,
    ISize: Fn(isize, isize) -> Option<isize> + Copy,
    USize: Fn(usize, usize) -> Option<usize> + Copy,
{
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
                    "invalid monomorphization of `{}` intrinsic: \
                    expected basic integer type, found {}",
                    name,
                    type_.description_for_error()
                ),
                "invalid generic argument",
                input.context.error_level,
            )
        })?;

    let arg1 = &input.arguments[0].value;
    let arg2 = &input.arguments[1].value;

    fn unchecked_op_impl<T: MemoryLoad + MemoryStore + Copy>(
        arg1: &MemoryRef,
        arg2: &MemoryRef,
        f: impl Fn(T, T) -> Option<T>,
        output_memory: &MemoryRef,
        name: &str,
    ) -> Result<MemoryRef> {
        let arg1 = arg1.load_value::<T>()?;
        let arg2 = arg2.load_value::<T>()?;
        let output = f(arg1, arg2).context(
            ErrorLevel::Detailed,
            format!("overflow in `{name}` intrinsic"),
        )?;
        output_memory.store_and_clone(&output)
    }

    match type_ {
        IntegerType::I8 => unchecked_op_impl::<i8>(arg1, arg2, fns.i8, input.output_memory, name),
        IntegerType::I16 => {
            unchecked_op_impl::<i16>(arg1, arg2, fns.i16, input.output_memory, name)
        }
        IntegerType::I32 => {
            unchecked_op_impl::<i32>(arg1, arg2, fns.i32, input.output_memory, name)
        }
        IntegerType::I64 => {
            unchecked_op_impl::<i64>(arg1, arg2, fns.i64, input.output_memory, name)
        }
        IntegerType::I128 => {
            unchecked_op_impl::<i128>(arg1, arg2, fns.i128, input.output_memory, name)
        }
        IntegerType::U8 => unchecked_op_impl::<u8>(arg1, arg2, fns.u8, input.output_memory, name),
        IntegerType::U16 => {
            unchecked_op_impl::<u16>(arg1, arg2, fns.u16, input.output_memory, name)
        }
        IntegerType::U32 => {
            unchecked_op_impl::<u32>(arg1, arg2, fns.u32, input.output_memory, name)
        }
        IntegerType::U64 => {
            unchecked_op_impl::<u64>(arg1, arg2, fns.u64, input.output_memory, name)
        }
        IntegerType::U128 => {
            unchecked_op_impl::<u128>(arg1, arg2, fns.u128, input.output_memory, name)
        }
        IntegerType::ISize => {
            unchecked_op_impl::<isize>(arg1, arg2, fns.isize, input.output_memory, name)
        }
        IntegerType::USize => {
            unchecked_op_impl::<usize>(arg1, arg2, fns.usize, input.output_memory, name)
        }
    }
}

#[derive(Clone)]
struct IntegerBoolTupleLayouts {
    i8: Arc<MemoryLayout>,
    i16: Arc<MemoryLayout>,
    i32: Arc<MemoryLayout>,
    i64: Arc<MemoryLayout>,
    i128: Arc<MemoryLayout>,
    isize: Arc<MemoryLayout>,
    u8: Arc<MemoryLayout>,
    u16: Arc<MemoryLayout>,
    u32: Arc<MemoryLayout>,
    u64: Arc<MemoryLayout>,
    u128: Arc<MemoryLayout>,
    usize: Arc<MemoryLayout>,
}

impl IntegerBoolTupleLayouts {
    fn new(context: Definitions) -> Result<Self> {
        let l = |type_: IntegerType| {
            Type::from(TupleType::new(vec![type_.into(), Type::BOOL])).memory_layout(context)
        };
        Ok(Self {
            i8: l(IntegerType::I8)?,
            i16: l(IntegerType::I16)?,
            i32: l(IntegerType::I32)?,
            i64: l(IntegerType::I64)?,
            i128: l(IntegerType::I128)?,
            isize: l(IntegerType::ISize)?,
            u8: l(IntegerType::U8)?,
            u16: l(IntegerType::U16)?,
            u32: l(IntegerType::U32)?,
            u64: l(IntegerType::U64)?,
            u128: l(IntegerType::U128)?,
            usize: l(IntegerType::USize)?,
        })
    }
}

#[allow(clippy::type_complexity, reason = "it's not that complex")]
fn op_with_overflow<I8, I16, I32, I64, I128, ISize, U8, U16, U32, U64, U128, USize>(
    input: BuiltinFunctionInput<'_, '_, '_>,
    tuple_layouts: &IntegerBoolTupleLayouts,
    fns: &IntegerFns<I8, I16, I32, I64, I128, ISize, U8, U16, U32, U64, U128, USize>,
    name: &str,
) -> Result<MemoryRef>
where
    I8: Fn(i8, i8) -> (i8, bool) + Copy,
    I16: Fn(i16, i16) -> (i16, bool) + Copy,
    I32: Fn(i32, i32) -> (i32, bool) + Copy,
    I64: Fn(i64, i64) -> (i64, bool) + Copy,
    I128: Fn(i128, i128) -> (i128, bool) + Copy,
    U8: Fn(u8, u8) -> (u8, bool) + Copy,
    U16: Fn(u16, u16) -> (u16, bool) + Copy,
    U32: Fn(u32, u32) -> (u32, bool) + Copy,
    U64: Fn(u64, u64) -> (u64, bool) + Copy,
    U128: Fn(u128, u128) -> (u128, bool) + Copy,
    ISize: Fn(isize, isize) -> (isize, bool) + Copy,
    USize: Fn(usize, usize) -> (usize, bool) + Copy,
{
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
                    "invalid monomorphization of `{}` intrinsic: \
                    expected basic integer type, found {}",
                    name,
                    type_.description_for_error(),
                ),
                "invalid generic argument",
                input.context.error_level,
            )
        })?;

    let arg1 = &input.arguments[0].value;
    let arg2 = &input.arguments[1].value;

    fn op_with_overflow_impl<T: MemoryLoad + MemoryStore + Copy>(
        arg1: &MemoryRef,
        arg2: &MemoryRef,
        f: impl Fn(T, T) -> (T, bool),
        tuple_layout: &MemoryLayout,
        output_memory: &MemoryRef,
    ) -> Result<MemoryRef> {
        let arg1 = arg1.load_value::<T>()?;
        let arg2 = arg2.load_value::<T>()?;
        let output = f(arg1, arg2);
        // TODO: leave padding uninitialized
        output_memory.fill(0)?;
        let fields = &tuple_layout
            .kind
            .as_struct_or_tuple()
            .context(ErrorLevel::Detailed, "layout kind mismatch")?
            .fields;
        output_memory
            .slice(
                fields[0].offset
                    ..fields[0].offset
                        + fields[0]
                            .layout
                            .size
                            .context(ErrorLevel::Detailed, "unsized type")?,
            )?
            .store_value(&output.0)?;
        output_memory
            .slice(
                fields[1].offset
                    ..fields[1].offset
                        + fields[1]
                            .layout
                            .size
                            .context(ErrorLevel::Detailed, "unsized type")?,
            )?
            .store_value(&output.1)?;
        Ok(output_memory.clone())
    }

    match type_ {
        IntegerType::I8 => {
            op_with_overflow_impl::<i8>(arg1, arg2, fns.i8, &tuple_layouts.i8, input.output_memory)
        }
        IntegerType::I16 => op_with_overflow_impl::<i16>(
            arg1,
            arg2,
            fns.i16,
            &tuple_layouts.i16,
            input.output_memory,
        ),
        IntegerType::I32 => op_with_overflow_impl::<i32>(
            arg1,
            arg2,
            fns.i32,
            &tuple_layouts.i32,
            input.output_memory,
        ),
        IntegerType::I64 => op_with_overflow_impl::<i64>(
            arg1,
            arg2,
            fns.i64,
            &tuple_layouts.i64,
            input.output_memory,
        ),
        IntegerType::I128 => op_with_overflow_impl::<i128>(
            arg1,
            arg2,
            fns.i128,
            &tuple_layouts.i128,
            input.output_memory,
        ),
        IntegerType::U8 => {
            op_with_overflow_impl::<u8>(arg1, arg2, fns.u8, &tuple_layouts.u8, input.output_memory)
        }
        IntegerType::U16 => op_with_overflow_impl::<u16>(
            arg1,
            arg2,
            fns.u16,
            &tuple_layouts.u16,
            input.output_memory,
        ),
        IntegerType::U32 => op_with_overflow_impl::<u32>(
            arg1,
            arg2,
            fns.u32,
            &tuple_layouts.u32,
            input.output_memory,
        ),
        IntegerType::U64 => op_with_overflow_impl::<u64>(
            arg1,
            arg2,
            fns.u64,
            &tuple_layouts.u64,
            input.output_memory,
        ),
        IntegerType::U128 => op_with_overflow_impl::<u128>(
            arg1,
            arg2,
            fns.u128,
            &tuple_layouts.u128,
            input.output_memory,
        ),
        IntegerType::ISize => op_with_overflow_impl::<isize>(
            arg1,
            arg2,
            fns.isize,
            &tuple_layouts.isize,
            input.output_memory,
        ),
        IntegerType::USize => op_with_overflow_impl::<usize>(
            arg1,
            arg2,
            fns.usize,
            &tuple_layouts.usize,
            input.output_memory,
        ),
    }
}

fn offset(input: BuiltinFunctionInput<'_, '_, '_>) -> Result<MemoryRef> {
    input.ensure_arg_count(2, 2)?;
    let ptr_type = input.params[0]
        .as_type()
        .context(ErrorLevel::Detailed, "expected type parameter")
        .or_err_span(input.call_span)?;
    let ptr_type = ptr_type.as_pointer().ok_or_else(|| {
        Error::new(
            ErrorId::InvalidMonomorphization,
            input.call_span,
            format!(
                "invalid `Ptr` type: expected a pointer, got {}",
                ptr_type.description_for_error()
            ),
            "unsupported type",
            ErrorLevel::Detailed,
        )
    })?;
    if ptr_type.target().is_unsized() {
        bail!(Error::new(
            ErrorId::InvalidMonomorphization,
            input.call_span,
            format!(
                "invalid `Ptr` type: expected a pointer to a sized type, but `{}` is unsized",
                ptr_type.target()
            ),
            "unsupported type",
            ErrorLevel::Detailed,
        ));
    }
    let ptr_value = input.arguments[0].value.load_value::<usize>()?;

    let delta_type = input.params[1]
        .as_type()
        .context(ErrorLevel::Detailed, "expected type parameter")
        .or_err_span(input.call_span)?;
    let output_ptr_value = if delta_type == &Type::USIZE {
        let offset = input.arguments[1].value.load_value::<usize>()?;
        ptr_value.checked_add(offset)
    } else if delta_type == &Type::ISIZE {
        let offset = input.arguments[1].value.load_value::<isize>()?;
        ptr_value.checked_add_signed(offset)
    } else {
        bail!(Error::new(
            ErrorId::InvalidMonomorphization,
            input.call_span,
            format!(
                "invalid `Delta` type: expected `usize` or `isize`, provided {}",
                delta_type
            ),
            "unsupported type",
            ErrorLevel::Detailed,
        ));
    };
    let output_ptr_value =
        output_ptr_value.context(ErrorLevel::Detailed, "overflow in offset intrinsic")?;
    input.output_memory.store_and_clone(&output_ptr_value)
}

fn write_via_move(input: BuiltinFunctionInput<'_, '_, '_>) -> Result<MemoryRef> {
    input.ensure_arg_count(1, 2)?;
    let arg1_ptr = input.arguments[0].value.load_value::<usize>()?;
    let arg1_target = input
        .context
        .memory()
        .load_ref(arg1_ptr, input.arguments[1].value.len())?;
    arg1_target.set_from(&input.arguments[1].value)?;
    Ok(MemoryRef::empty())
}
