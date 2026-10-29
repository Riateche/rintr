//! Intrinsics that answer a question about a type rather than about a value.

use {
    crate::{
        Error, ErrorId, ErrorLevel, Result, bail,
        builtins::{BuiltinFunctionInput, intrinsics::dispatch::type_param, override_fn},
        context::InterpreterContext,
        execution::MemoryRef,
        layout::{FieldMemoryLayout, MemoryLayoutKind},
        packages::Definitions,
        type_::{Type, pointee_byte_size},
    },
    std::sync::Arc,
};

pub fn override_type_info_intrinsics(context: &mut InterpreterContext) -> Result<()> {
    override_fn(context, "core::intrinsics::size_of", |input| {
        input.ensure_arg_count(1, 0)?;
        let output = type_param(&input, 0)?.byte_size(input.context.definitions)?;
        input.output_memory.store_and_clone(&output)
    })?;
    // Every `MemoryLayout::alignment` in this interpreter is 1: primitives are laid out
    // with an alignment of 1 and a composite takes the widest of its fields, so memory is
    // packed without padding and there is nothing an alignment could be but 1. Computing
    // it from the layout would only add a way to fail.
    override_fn(context, "core::intrinsics::align_of", |input| {
        input.ensure_arg_count(1, 0)?;
        input.output_memory.store_and_clone::<usize>(&1)
    })?;
    override_fn(context, "core::intrinsics::size_of_val", |input| {
        input.ensure_arg_count(1, 1)?;
        let output = pointee_byte_size(
            &input.arguments[0].value,
            type_param(&input, 0)?,
            input.context.definitions,
        )?;
        input.output_memory.store_and_clone(&output)
    })?;
    // Alignment is always 1 here; see the `align_of` comment above.
    override_fn(context, "core::intrinsics::align_of_val", |input| {
        input.ensure_arg_count(1, 1)?;
        input.output_memory.store_and_clone::<usize>(&1)
    })?;
    override_fn(context, "core::intrinsics::needs_drop", |input| {
        input.ensure_arg_count(1, 0)?;
        let layout = type_param(&input, 0)?.memory_layout(input.context.definitions)?;
        input.output_memory.store_and_clone(&layout.needs_drop)
    })?;
    override_fn(context, "core::intrinsics::variant_count", variant_count)?;
    override_fn(context, "core::intrinsics::offset_of", offset_of)?;
    override_fn(context, "core::intrinsics::type_name", type_name)?;

    override_fn(
        context,
        "core::intrinsics::assert_inhabited",
        assert_inhabited,
    )?;
    // These two ask whether a type's validity invariant admits the all-zero or an
    // uninitialized bit pattern, which this interpreter does not model: a type carries a
    // layout, not a set of valid values. Deliberately permissive rather than absent, so
    // that `mem::zeroed` and `mem::uninitialized` work at all.
    for path in [
        "core::intrinsics::assert_zero_valid",
        "core::intrinsics::assert_mem_uninitialized_valid",
    ] {
        override_fn(context, path, |input| {
            input.ensure_arg_count(1, 0)?;
            Ok(MemoryRef::empty())
        })?;
    }

    override_fn(context, "core::intrinsics::transmute", transmute)?;
    override_fn(context, "core::intrinsics::transmute_unchecked", transmute)?;
    Ok(())
}

/// `assert_inhabited::<T>()`: guards `MaybeUninit::assume_init`, where conjuring a value
/// of an uninhabited type is the thing being ruled out.
fn assert_inhabited(input: BuiltinFunctionInput<'_, '_, '_>) -> Result<MemoryRef> {
    input.ensure_arg_count(1, 0)?;
    let type_ = type_param(&input, 0)?;
    if is_uninhabited(type_, input.context.definitions)? {
        bail!(Error::new(
            ErrorId::UndefinedBehavior,
            input.call_span,
            format!("undefined behavior: producing a value of type `{type_}`"),
            "uninhabited type",
            input.context.error_level,
        ));
    }
    Ok(MemoryRef::empty())
}

/// Whether `type_` has no values at all.
///
/// `!` and an enum with no variants are the cases that arise. Uninhabitedness is really
/// structural -- a struct with an uninhabited field has no values either -- but nothing
/// asks for that yet, and answering "inhabited" is the permissive direction.
fn is_uninhabited(type_: &Type, context: Definitions<'_>) -> Result<bool> {
    if type_ == &Type::Never {
        return Ok(true);
    }
    let layout = type_.memory_layout(context)?;
    Ok(layout
        .kind
        .as_enum()
        .is_some_and(|layout| layout.variants.is_empty()))
}

/// `variant_count::<T>()`: how many variants the enum `T` declares.
fn variant_count(input: BuiltinFunctionInput<'_, '_, '_>) -> Result<MemoryRef> {
    input.ensure_arg_count(1, 0)?;
    let type_ = type_param(&input, 0)?;
    let layout = type_.memory_layout(input.context.definitions)?;
    let count = layout
        .kind
        .as_enum()
        .ok_or_else(|| {
            Error::new(
                ErrorId::InvalidMonomorphization,
                input.call_span,
                format!(
                    "invalid monomorphization of `variant_count` intrinsic: \
                     expected an enum, found {}",
                    type_.description_for_error()
                ),
                "invalid generic argument",
                input.context.error_level,
            )
        })?
        .variants
        .len();
    input.output_memory.store_and_clone(&count)
}

/// `offset_of::<T>(variant, field)`: where a field sits inside its container.
///
/// Both arguments are ordinary values rather than const generics, which is how `rustc`
/// lowers the `offset_of!` macro. `variant` is 0 for everything but an enum.
fn offset_of(input: BuiltinFunctionInput<'_, '_, '_>) -> Result<MemoryRef> {
    input.ensure_arg_count(1, 2)?;
    let type_ = type_param(&input, 0)?;
    let variant = input.arguments[0].value.load_value::<u32>()? as usize;
    let field = input.arguments[1].value.load_value::<u32>()? as usize;
    let layout = type_.memory_layout(input.context.definitions)?;
    let invalid = |what: &str| {
        Error::new(
            ErrorId::InvalidMonomorphization,
            input.call_span,
            format!("`offset_of` on {}: {what}", type_.description_for_error()),
            "invalid field",
            input.context.error_level,
        )
    };
    let fields: &[FieldMemoryLayout] = match &layout.kind {
        MemoryLayoutKind::StructOrTuple(layout) => &layout.fields,
        MemoryLayoutKind::Union(layout) => &layout.fields,
        MemoryLayoutKind::Enum(layout) => {
            &layout
                .variants
                .get(variant)
                .ok_or_else(|| invalid(&format!("no variant {variant}")))?
                .fields
        }
        MemoryLayoutKind::Array(_) | MemoryLayoutKind::Single => {
            bail!(invalid("not a type with fields"))
        }
    };
    let offset = fields
        .get(field)
        .ok_or_else(|| invalid(&format!("no field {field}")))?
        .offset;
    input.output_memory.store_and_clone(&offset)
}

/// `type_name::<T>()`: the type's name as a `&'static str`.
///
/// The bytes are interned alongside the program's string literals, so asking twice yields
/// the same pointer and the allocation outlives the call -- which is what `'static` means
/// here.
fn type_name(input: BuiltinFunctionInput<'_, '_, '_>) -> Result<MemoryRef> {
    input.ensure_arg_count(1, 0)?;
    let name = type_param(&input, 0)?.to_string();
    let buffer = input
        .context
        .definitions
        .instantiations
        .byte_literals
        .get_or_compute(name.as_bytes(), input.context.error_level, || {
            let buffer = input.context.memory().allocate_buffer(name.len(), 1)?;
            buffer.as_ref().set_from_slice(name.as_bytes())?;
            Ok(Arc::new(buffer))
        })?;
    let word = size_of::<usize>();
    input
        .output_memory
        .slice(..word)?
        .store_value(&buffer.buffer().range().start)?;
    input
        .output_memory
        .slice(word..)?
        .store_value(&name.len())?;
    Ok(input.output_memory.clone())
}

fn transmute(input: BuiltinFunctionInput<'_, '_, '_>) -> Result<MemoryRef> {
    input.ensure_arg_count(2, 1)?;
    let source_type = type_param(&input, 0)?;
    let destination_type = type_param(&input, 1)?;
    let source_size = source_type.byte_size(input.context.definitions)?;
    let destination_size = destination_type.byte_size(input.context.definitions)?;
    if source_size != destination_size {
        bail!(Error::new(
            ErrorId::InvalidMonomorphization,
            input.call_span,
            format!(
                "invalid transmute from `{source_type}` ({source_size} bytes) \
                 to `{destination_type}` ({destination_size} bytes)"
            ),
            "size mismatch",
            ErrorLevel::Detailed,
        ));
    }
    input.output_memory.set_from(&input.arguments[0].value)?;
    Ok(input.output_memory.clone())
}
