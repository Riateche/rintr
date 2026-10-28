//! What it takes to drop a value, as a function anything can call.

use {
    crate::{
        definitions::{Knowns, MethodDefinition, ResolvedTraitImpl},
        error::{Context, ErrorLevel, Result, WithErrSpan},
        execution::{ExecutionContext, MemoryRef, call_function},
        layout::MemoryLayoutKind,
        packages::{Definitions, TraitRequest},
        type_::{Type, load_pointee},
        well_known::WELL_KNOWN,
    },
    proc_macro2::Span,
    std::borrow::Cow,
    syn::Ident,
};

/// Drop the value `ptr` points at, as `ptr::drop_in_place` does.
///
/// This is the body of a [`FunctionImplementation::DropCode`](crate::definitions::FunctionImplementation::DropCode)
/// function. `type_` is expected to be concrete at the time of execution.
/// Calls the type's `Drop` implementation, then drops its fields.
/// `ptr` must be an pointer to an initialized value of type `type_`.
///
/// `ptr` is read before anything else happens, which is what lets every nested drop reuse
/// the frame's single [`DROP_ARG_MEMORY`](crate::execution::FrameLayout) slot.
pub fn execute_drop_code(
    context: &mut ExecutionContext<'_, '_>,
    type_: &Type,
    ptr: &MemoryRef,
    span: &Span,
) -> Result<()> {
    // A pointer to a slice is wide, and following it yields the `[T; n]`,
    // which is what makes dropping the elements of a slice possible.
    let (memory, type_) = load_pointee(ptr, type_, context.definitions).or_err_span(span)?;

    let memory_layout = type_.memory_layout(context.definitions)?;
    if !memory_layout.needs_drop {
        return Ok(());
    }
    if let Some(drop_fn) = &memory_layout.drop_impl_method {
        let drop_arg_memory = context.frame.drop_arg_memory()?;
        drop_arg_memory.store_value(&memory.addr())?;
        call_function(
            context,
            drop_fn.as_function(),
            vec![(Cow::Borrowed(span), drop_arg_memory.clone())],
            &MemoryRef::empty(),
            span,
            None,
        )?;
    }
    match &memory_layout.kind {
        MemoryLayoutKind::StructOrTuple(layout) => {
            for field in &layout.fields {
                if !field.layout.needs_drop {
                    continue;
                }
                let size = field
                    .layout
                    .size
                    .context(ErrorLevel::Detailed, "unsized field in drop")?;
                let field_memory = memory.slice(field.offset..field.offset + size)?;
                context.call_drop_code(&field_memory, &field.type_, span)?;
            }
        }
        MemoryLayoutKind::Array(layout) => {
            let count = layout
                .len
                .context(context.error_level, "cannot drop a slice in place")?;
            for index in 0..count {
                let item_memory =
                    memory.slice(index * layout.stride..(index + 1) * layout.stride)?;
                context.call_drop_code(&item_memory, &layout.item_type, span)?;
            }
        }
        MemoryLayoutKind::Enum(layout) => {
            // TODO: deduplicate
            let variant_layout = if let Some(range) = layout.discriminant_byte_range.clone() {
                let discriminant = memory.slice(range)?;
                layout
                    .variants
                    .iter()
                    .find(|variant| {
                        discriminant
                            .data_equals_slice(&variant.discriminant)
                            .is_ok_and(|x| x)
                    })
                    .context(context.error_level, "invalid discriminant value")?
            } else {
                layout
                    .variants
                    .first()
                    .context(context.error_level, "empty enum at run time")?
            };
            for field in &variant_layout.fields {
                if !field.layout.needs_drop {
                    continue;
                }
                let size = field
                    .layout
                    .size
                    .context(ErrorLevel::Detailed, "unsized field in drop")?;
                let field_memory = memory.slice(field.offset..field.offset + size)?;
                context.call_drop_code(&field_memory, &field.type_, span)?;
            }
        }
        // Nothing knows which field is live, so Rust never drops one -- which is why it
        // requires them to be `Copy` or `ManuallyDrop`. Any `Drop` impl on the union itself
        // has already run above.
        MemoryLayoutKind::Union(_) => {}
        MemoryLayoutKind::Single => {}
    }

    Ok(())
}

/// The `Drop` implementation for `type_`, if it has one.
pub fn find_drop_impl(
    context: Definitions<'_>,
    type_: &Type,
    knowns: &Knowns,
    error_level: ErrorLevel,
) -> Option<ResolvedTraitImpl> {
    context
        .find_trait_impl(
            type_,
            TraitRequest::Path(&WELL_KNOWN.traits.drop),
            knowns,
            error_level,
        )
        .ok()
        .flatten()
}

pub fn find_drop_impl_fn(
    context: Definitions<'_>,
    type_: &Type,
    knowns: &Knowns,
    error_level: ErrorLevel,
) -> Result<Option<MethodDefinition>> {
    let Some(drop_impl) = find_drop_impl(context, type_, knowns, error_level) else {
        return Ok(None);
    };
    drop_impl
        .method(&Ident::new("drop", Span::call_site()))
        .cloned()
        .map(Some)
}
