//! What it takes to drop a value, as a function anything can call.

use {
    crate::{
        definitions::{Knowns, MethodDefinition, ResolvedTraitImpl},
        error::{Context, ErrorLevel, Result, WithErrSpan},
        execution::{ExecutionContext, MemoryRef, box_pointee, call_function},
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
    // What a box owns is dropped before the box's own `Drop::drop` runs, which only frees
    // the allocation. The compiler does this, not `alloc`, so the source has no trace of it.
    if let Some(target) = type_.box_target() {
        let (pointee, pointee_type) =
            box_pointee(&memory, &type_, context.definitions, context.error_level)
                .or_err_span(span)?;
        // Asked here rather than left to the drop code: a `str` has nothing to drop, and the
        // thin pointer the drop code is handed could not say how long it is.
        if pointee_type.memory_layout(context.definitions)?.needs_drop {
            tracing::trace!("dropping the `{target}` owned by a box");
            context.call_drop_code(&pointee, &pointee_type, span)?;
        }
    }
    if let Some(drop_fn) = &memory_layout.drop_impl_method {
        call_drop_impl(context, drop_fn, &memory, memory_layout.alignment, span)?;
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
            let variant_layout = layout.active_variant(&memory)?;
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

/// Run `Drop::drop` on the value at `memory`, and nothing else: its fields are not dropped.
///
/// `alignment` stands in for the address of a value with no bytes, as in `Rvalue::Ref`.
pub fn call_drop_impl(
    context: &mut ExecutionContext<'_, '_>,
    drop_fn: &MethodDefinition,
    memory: &MemoryRef,
    alignment: usize,
    span: &Span,
) -> Result<()> {
    let drop_arg_memory = context.frame.drop_arg_memory()?;
    // Never null, like any `&mut self`: see `Rvalue::Ref`.
    let address = match memory.addr() {
        0 => alignment,
        address => address,
    };
    drop_arg_memory.store_value(&address)?;
    call_function(
        context,
        drop_fn.as_function(),
        vec![(Cow::Borrowed(span), drop_arg_memory.clone())],
        &MemoryRef::empty(),
        span,
        None,
    )?;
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
