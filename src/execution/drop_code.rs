//! What it takes to drop a value, as a function anything can call.

use {
    crate::{
        bail,
        definitions::{EnumVariantDiscriminantValue, Knowns, MethodDefinition, ResolvedTraitImpl},
        error::{Context, ErrorLevel, Result, WithErrSpan},
        execution::{ExecutionContext, MemoryRef, call_function},
        operators::WELL_KNOWN_TRAITS,
        packages::{Definitions, TraitRequest},
        type_::{Type, load_pointee},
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
    match &type_ {
        Type::Numeric(_)
        | Type::Str
        | Type::Never
        | Type::Slice(_)
        | Type::Fn(_)
        | Type::Ref(_)
        | Type::Pointer(_) => {
            // No drop needed.
        }
        Type::Tuple(type_) => {
            let mut pos = 0;
            for field in type_.fields() {
                let size = field.byte_size(context.definitions)?;
                let field_memory = memory.slice(pos..pos + size)?;
                context.call_drop_code(&field_memory, field, span)?;
                pos += size;
            }
        }
        Type::Array(type_) => {
            let count = type_
                .length_value()
                .context(context.error_level, "array length is not a concrete value")?;
            let size = type_.element_layout(context.definitions)?;
            for index in 0..count {
                let item_memory = memory.slice(index * size..(index + 1) * size)?;
                context.call_drop_code(&item_memory, type_.item(), span)?;
            }
        }
        Type::Enum(_) | Type::Struct(_) => {
            drop_aggregate(context, &type_, &memory, span)?;
        }
        Type::Parameter(_) | Type::Infer | Type::Unknown(_) | Type::AssociatedType(_) => bail!(
            context.error_level,
            "unresolved type {type_:?} during execution"
        ),
    }
    Ok(())
}

/// Run a struct's or enum's `Drop` implementation, then drop its fields.
fn drop_aggregate(
    context: &mut ExecutionContext<'_, '_>,
    type_: &Type,
    memory: &MemoryRef,
    span: &Span,
) -> Result<()> {
    // Type should be concrete - no `Knowns` needed.
    if let Some(drop_fn) = find_drop_impl_fn(
        context.definitions,
        type_,
        &Knowns::EMPTY,
        context.error_level,
    )? {
        let drop_arg_memory = context.frame.drop_arg_memory()?;
        drop_arg_memory.store_value(&memory.addr())?;
        call_function(
            context,
            drop_fn.as_function(),
            vec![(Cow::Borrowed(span), drop_arg_memory.clone())],
            &MemoryRef::empty(),
            span,
        )?;
    }

    let (fields_memory, fields_definition) = match type_ {
        Type::Enum(type_) => {
            // Type should be concrete - no `Knowns` needed.
            let definition =
                type_.enum_definition(context.definitions, &Knowns::EMPTY, context.error_level)?;
            if definition.has_discriminant_bytes() {
                let byte_size = definition.discriminant_type().byte_size();
                let discriminant_value = EnumVariantDiscriminantValue::load_from_memory(
                    &memory.slice(..byte_size).with_err_span(span)?,
                    definition.discriminant_type(),
                )
                .with_err_span(span)?;
                let variant = definition.variant_by_discriminant(&discriminant_value)?;
                let fields_memory = memory.slice(byte_size..)?;
                (fields_memory, variant.fields().clone())
            } else {
                let fields = definition
                    .variants()
                    .first()
                    .context(context.error_level, "empty enum cannot have values")?
                    .fields()
                    .clone();
                (memory.clone(), fields)
            }
        }
        Type::Struct(type_) => {
            // Type should be concrete - no `Knowns` needed.
            let definition = type_.struct_definition(
                context.definitions,
                &Knowns::EMPTY,
                context.error_level,
            )?;
            (memory.clone(), definition.fields().clone())
        }
        _ => unreachable!(),
    };

    let mut pos = 0;
    for field in fields_definition.fields() {
        let size = field.type_().byte_size(context.definitions)?;
        let field_memory = fields_memory.slice(pos..pos + size)?;
        context.call_drop_code(&field_memory, field.type_(), span)?;
        pos += size;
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
            TraitRequest::Path(&WELL_KNOWN_TRAITS.drop),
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
