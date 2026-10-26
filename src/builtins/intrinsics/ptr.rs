//! Intrinsics that compute with a pointer's address or take one apart.
//!
//! Addresses here are real host addresses and every layout's alignment is 1, so an
//! alignment-shaped computation on an address is faithful but of little use: the result
//! names no live buffer.

use {
    crate::{
        Error, ErrorId, ErrorLevel, Result, bail,
        builtins::{BuiltinFunctionInput, intrinsics::dispatch::type_param, override_fn},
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
    Ok(())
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
