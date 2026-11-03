use {
    crate::{
        context::InterpreterContext,
        definitions::{InherentImpl, Knowns, TraitImpl},
        error::{ErrorLevel, Result, unsupported},
        path_resolver::PathContext,
        scoped::ImplBlock,
        type_::syn_type_to_type,
    },
    quote::ToTokens,
    std::sync::Arc,
};

/// Registers `impl` blocks, skipping the ones we can't parse.
///
/// Walks the blocks [scope initialization](crate::init_scopes) collected, wherever they were
/// declared: an `impl` inside a function body is registered exactly like a top-level one, so
/// what it implements is available throughout the program.
pub fn register_impls(context: &mut InterpreterContext, impl_blocks: &[ImplBlock]) -> Result<()> {
    for impl_block in impl_blocks {
        register_impl(context, impl_block)?;
    }
    Ok(())
}

fn register_impl(context: &mut InterpreterContext, impl_block: &ImplBlock) -> Result<()> {
    let impl_scope_path = &impl_block.scope;
    let item_impl = &impl_block.syn;
    let package_id = impl_scope_path.package_id().clone();

    let self_type = match syn_type_to_type(
        context.definitions(),
        impl_scope_path,
        &item_impl.self_ty,
        PathContext::Regular,
        // Self type should be parse-able without use of bounds.
        &Knowns::EMPTY,
        None,
        ErrorLevel::Minimal,
    ) {
        Ok(t) => t,
        Err(err) => {
            tracing::trace!(
                "skipping impl for unsupported type: {:?} (error: {})",
                &item_impl.self_ty.to_token_stream(),
                err.message()
            );
            context
                .scopes
                .add_failed_impl(&package_id, Arc::clone(item_impl), err)?;
            return Ok(());
        }
    };
    context.scopes.scope_mut(impl_scope_path)?.self_type = Some(self_type.clone());

    if let Some((trait_path, _for)) = &item_impl.trait_ {
        if let Some(negative) = &item_impl.modifiers.polarity {
            context.scopes.add_failed_impl(
                &package_id,
                Arc::clone(item_impl),
                unsupported(negative, "negative impl", ErrorLevel::Minimal),
            )?;
            return Ok(());
        }

        match TraitImpl::parse(
            context.definitions(),
            impl_scope_path,
            Arc::clone(item_impl),
            Arc::clone(&impl_block.items),
            ErrorLevel::Minimal,
        ) {
            Ok(trait_impl) => {
                tracing::trace!(
                    "registering impl {} for {}",
                    trait_impl.trait_instance(),
                    trait_impl.self_type()
                );
                context.scopes.add_trait_impl(&package_id, trait_impl)?;
            }
            Err(err) => {
                tracing::trace!(
                    "skipping trait impl {} for {} (error: {})",
                    trait_path.to_token_stream(),
                    item_impl.self_ty.to_token_stream(),
                    err.message()
                );
                context
                    .scopes
                    .add_failed_impl(&package_id, Arc::clone(item_impl), err)?;
            }
        }
    } else {
        // Not trait impl, just regular impl.
        match InherentImpl::parse(
            context.definitions(),
            impl_scope_path,
            Arc::clone(item_impl),
            Arc::clone(&impl_block.items),
            ErrorLevel::Minimal,
        ) {
            Ok(impl_) => {
                context.scopes.add_impl(&package_id, impl_)?;
            }
            Err(err) => {
                tracing::trace!(
                    "skipping impl for unsupported type: {:?} (error: {})",
                    &item_impl.self_ty.to_token_stream(),
                    err.message()
                );
                context
                    .scopes
                    .add_failed_impl(&package_id, Arc::clone(item_impl), err)?;
            }
        }
    }
    Ok(())
}
