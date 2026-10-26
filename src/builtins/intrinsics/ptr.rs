//! Intrinsics that compute with a pointer's address or take one apart.
//!
//! Addresses here are real host addresses and every layout's alignment is 1, so an
//! alignment-shaped computation on an address is faithful but of little use: the result
//! names no live buffer.

use {
    crate::{
        Error, ErrorId, ErrorLevel, Result, bail,
        builtins::{
            BuiltinFunctionInput,
            intrinsics::dispatch::{OrUb, ensure_or_ub, type_param},
            override_fn,
        },
        context::InterpreterContext,
        error::undefined_behavior_spanless,
        execution::MemoryRef,
        type_::Type,
    },
    itertools::Itertools,
};

pub fn override_ptr_intrinsics(context: &mut InterpreterContext) -> Result<()> {
    override_fn(context, "core::intrinsics::offset", offset)?;
    override_fn(
        context,
        "core::intrinsics::aggregate_raw_ptr",
        aggregate_raw_ptr,
    )?;
    override_fn(context, "core::intrinsics::ptr_metadata", ptr_metadata)?;
    override_fn(context, "core::intrinsics::arith_offset", arith_offset)?;
    override_fn(
        context,
        "core::intrinsics::ptr_offset_from",
        ptr_offset_from,
    )?;
    override_fn(
        context,
        "core::intrinsics::ptr_offset_from_unsigned",
        ptr_offset_from_unsigned,
    )?;
    override_fn(context, "core::intrinsics::ptr_mask", ptr_mask)?;
    override_fn(
        context,
        "core::intrinsics::slice_get_unchecked",
        slice_get_unchecked,
    )?;
    Ok(())
}

/// `slice_get_unchecked(slice_ptr, index)`: a pointer to one element, unchecked.
///
/// Real Rust calls an out-of-range index undefined: a backend is
/// allowed to skip the bounds check.
///
/// The generic arguments are `[ItemPtr, SlicePtr, T]`; only `T` matters, since the two
/// pointer types differ from each other and from the result only in what they point at.
fn slice_get_unchecked(input: BuiltinFunctionInput<'_, '_, '_>) -> Result<MemoryRef> {
    input.ensure_arg_count(3, 2)?;
    let item = type_param(&input, 2)?;
    let stride = item.byte_size(input.context.definitions)?;
    let word = size_of::<usize>();
    let slice = &input.arguments[0].value;
    let address = slice.slice(..word)?.load_value::<usize>()?;
    let length = slice.slice(word..2 * word)?.load_value::<usize>()?;
    let index = input.arguments[1].value.load_value::<usize>()?;
    ensure_or_ub!(
        index < length,
        "`slice_get_unchecked` was given index {index} for a slice of length {length}"
    );
    let output = index
        .checked_mul(stride)
        .and_then(|offset| address.checked_add(offset))
        .or_ub("the address computation in `slice_get_unchecked` overflowed")?;
    input.output_memory.store_and_clone(&output)
}

/// `arith_offset(dst, offset)`: step a pointer by whole elements, wrapping.
///
/// This is what `ptr::wrapping_add` and `ptr::wrapping_offset` are for, so wrapping is the
/// whole point: unlike [`offset`], an address computation that leaves the allocation is
/// defined here, and only dereferencing the result would not be.
fn arith_offset(input: BuiltinFunctionInput<'_, '_, '_>) -> Result<MemoryRef> {
    input.ensure_arg_count(1, 2)?;
    let stride = type_param(&input, 0)?.byte_size(input.context.definitions)?;
    let address = input.arguments[0].value.load_value::<usize>()?;
    let count = input.arguments[1].value.load_value::<isize>()?;
    // Through the unsigned two's-complement representation, so that a negative count
    // wraps rather than needing a signed multiply that could overflow.
    let delta = count.cast_unsigned().wrapping_mul(stride);
    input
        .output_memory
        .store_and_clone(&address.wrapping_add(delta))
}

/// `ptr_offset_from(ptr, base)`: how far apart two pointers are, in whole elements.
fn ptr_offset_from(input: BuiltinFunctionInput<'_, '_, '_>) -> Result<MemoryRef> {
    input.ensure_arg_count(1, 2)?;
    let (distance, negative) = element_distance(&input, "ptr_offset_from")?;
    let output = isize::try_from(distance)
        .ok()
        .and_then(|distance| {
            if negative {
                distance.checked_neg()
            } else {
                Some(distance)
            }
        })
        .or_ub("the element distance in `ptr_offset_from` does not fit in an `isize`")?;
    input.output_memory.store_and_clone(&output)
}

/// `ptr_offset_from_unsigned(ptr, base)`: as [`ptr_offset_from`], but `ptr` must not be
/// before `base`. This is what gives a slice iterator its length.
fn ptr_offset_from_unsigned(input: BuiltinFunctionInput<'_, '_, '_>) -> Result<MemoryRef> {
    input.ensure_arg_count(1, 2)?;
    let (distance, negative) = element_distance(&input, "ptr_offset_from_unsigned")?;
    ensure_or_ub!(
        !negative,
        "`ptr_offset_from_unsigned` was given a pointer before its base"
    );
    input.output_memory.store_and_clone(&distance)
}

/// How far the first pointer argument is from the second, in whole elements, and which way.
///
/// Both intrinsics also require the two pointers to be in the same allocation. That is not
/// checked: the stack is one buffer, so buffer identity would accept pointers into different
/// locals while rejecting nothing a real program does on purpose.
fn element_distance(input: &BuiltinFunctionInput<'_, '_, '_>, name: &str) -> Result<(usize, bool)> {
    let pointee = type_param(input, 0)?;
    let stride = pointee.byte_size(input.context.definitions)?;
    // The public wrappers assert this before calling, so reaching it means the intrinsic
    // was called directly -- with nothing a distance in elements could mean.
    ensure_or_ub!(stride != 0, "`{name}` on the zero-sized type `{pointee}`");
    let pointer = input.arguments[0].value.load_value::<usize>()?;
    let base = input.arguments[1].value.load_value::<usize>()?;
    let (distance, negative) = if pointer >= base {
        (pointer - base, false)
    } else {
        (base - pointer, true)
    };
    ensure_or_ub!(
        distance % stride == 0,
        "the {distance}-byte distance given to `{name}` is not a multiple of the \
         {stride}-byte size of `{pointee}`"
    );
    Ok((distance / stride, negative))
}

/// `ptr_mask(ptr, mask)`: keep only the masked bits of an address.
///
/// Of limited use here even though it is faithful: every layout's alignment is 1 and
/// addresses are real host addresses, so masking one for alignment yields an address that
/// names no live buffer.
fn ptr_mask(input: BuiltinFunctionInput<'_, '_, '_>) -> Result<MemoryRef> {
    input.ensure_arg_count(1, 2)?;
    let address = input.arguments[0].value.load_value::<usize>()?;
    let mask = input.arguments[1].value.load_value::<usize>()?;
    input.output_memory.store_and_clone(&(address & mask))
}

/// `offset(dst, offset)` intrinsic: step a pointer by whole elements.
///
/// The offset counts elements, not bytes -- `core`'s `ptr::add` and `ptr::offset` pass a
/// count straight through -- so it has to be scaled by the pointee's size here. Overflowing
/// the address computation is undefined behaviour, which is detectable and so reported.
fn offset(input: BuiltinFunctionInput<'_, '_, '_>) -> Result<MemoryRef> {
    input.ensure_arg_count(2, 2)?;
    let pointer_type = type_param(&input, 0)?;
    let pointer_type = pointer_type.as_pointer().ok_or_else(|| {
        Error::new(
            ErrorId::InvalidMonomorphization,
            input.call_span,
            format!(
                "invalid `Ptr` type: expected a pointer, got {}",
                pointer_type.description_for_error()
            ),
            "unsupported type",
            ErrorLevel::Detailed,
        )
    })?;
    if pointer_type.target().is_unsized() {
        bail!(Error::new(
            ErrorId::InvalidMonomorphization,
            input.call_span,
            format!(
                "invalid `Ptr` type: expected a pointer to a sized type, but `{}` is unsized",
                pointer_type.target()
            ),
            "unsupported type",
            ErrorLevel::Detailed,
        ));
    }
    let stride = pointer_type.target().byte_size(input.context.definitions)?;
    let address = input.arguments[0].value.load_value::<usize>()?;

    let delta_type = type_param(&input, 1)?;
    let output_address = if delta_type == &Type::USIZE {
        let count = input.arguments[1].value.load_value::<usize>()?;
        count
            .checked_mul(stride)
            .and_then(|delta| address.checked_add(delta))
    } else if delta_type == &Type::ISIZE {
        let count = input.arguments[1].value.load_value::<isize>()?;
        isize::try_from(stride)
            .ok()
            .and_then(|stride| count.checked_mul(stride))
            .and_then(|delta| address.checked_add_signed(delta))
    } else {
        bail!(Error::new(
            ErrorId::InvalidMonomorphization,
            input.call_span,
            format!("invalid `Delta` type: expected `usize` or `isize`, provided {delta_type}"),
            "unsupported type",
            ErrorLevel::Detailed,
        ));
    };
    let output_address = output_address.ok_or_else(|| {
        undefined_behavior_spanless(
            "the address computation in the `offset` intrinsic overflowed",
            input.context.error_level,
        )
    })?;
    input.output_memory.store_and_clone(&output_address)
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
