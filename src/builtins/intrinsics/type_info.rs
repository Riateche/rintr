//! Intrinsics that answer a question about a type rather than about a value.

use crate::{
    Error, ErrorId, ErrorLevel, Result, bail,
    builtins::{BuiltinFunctionInput, intrinsics::dispatch::type_param, override_fn},
    context::InterpreterContext,
    execution::MemoryRef,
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
    override_fn(context, "core::intrinsics::transmute", transmute)?;
    override_fn(context, "core::intrinsics::transmute_unchecked", transmute)?;
    Ok(())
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
