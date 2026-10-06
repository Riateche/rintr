use {
    crate::{
        ScopePath, bail,
        context::InterpreterContext,
        definitions::{InherentImpl, Knowns, TraitImpl},
        error::{ErrorLevel, Result, unsupported},
        path_resolver::PathContext,
        scope_path::ScopePathComponent,
        type_::syn_type_to_type,
    },
    quote::ToTokens,
    std::sync::Arc,
};

/// Registers `impl` blocks, skipping the ones we can't parse.
///
/// Takes the items by value: every `impl` block is moved into an `Arc` without cloning.
pub fn register_impls(
    context: &mut InterpreterContext,
    scope_path: &ScopePath,
    items: impl Iterator<Item = syn::Item>,
) -> Result<()> {
    for item in items {
        match item {
            syn::Item::Impl(item_impl) => {
                let impl_scope_path = scope_path.join(ScopePathComponent::impl_(&item_impl));
                let item_impl = Arc::new(item_impl);

                let self_type = match syn_type_to_type(
                    context.definitions(),
                    &impl_scope_path,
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
                        context.scopes.add_failed_impl(
                            scope_path.package_id(),
                            Arc::clone(&item_impl),
                            err,
                        )?;
                        continue;
                    }
                };
                context.scopes.scope_mut(&impl_scope_path)?.self_type = Some(self_type.clone());

                if let Some((negative, trait_path, _for)) = &item_impl.trait_ {
                    if let Some(negative) = negative {
                        context.scopes.add_failed_impl(
                            scope_path.package_id(),
                            Arc::clone(&item_impl),
                            unsupported(negative, "negative impl", ErrorLevel::Minimal),
                        )?;
                        continue;
                    }

                    match TraitImpl::parse(
                        context.definitions(),
                        &impl_scope_path,
                        Arc::clone(&item_impl),
                        ErrorLevel::Minimal,
                    ) {
                        Ok(trait_impl) => {
                            tracing::trace!(
                                "registering impl {} for {}",
                                trait_impl.trait_instance(),
                                trait_impl.self_type()
                            );
                            context
                                .scopes
                                .add_trait_impl(impl_scope_path.package_id(), trait_impl)?;
                        }
                        Err(err) => {
                            tracing::trace!(
                                "skipping trait impl {} for {} (error: {})",
                                trait_path.to_token_stream(),
                                item_impl.self_ty.to_token_stream(),
                                err.message()
                            );
                            context.scopes.add_failed_impl(
                                scope_path.package_id(),
                                Arc::clone(&item_impl),
                                err,
                            )?;
                            continue;
                        }
                    }
                } else {
                    // Not trait impl, just regular impl.
                    match InherentImpl::parse(
                        context.definitions(),
                        &impl_scope_path,
                        Arc::clone(&item_impl),
                        ErrorLevel::Minimal,
                    ) {
                        Ok(impl_) => {
                            context
                                .scopes
                                .add_impl(impl_scope_path.package_id(), impl_)?;
                        }
                        Err(err) => {
                            tracing::trace!(
                                "skipping impl for unsupported type: {:?} (error: {})",
                                &item_impl.self_ty.to_token_stream(),
                                err.message()
                            );
                            context.scopes.add_failed_impl(
                                scope_path.package_id(),
                                Arc::clone(&item_impl),
                                err,
                            )?;
                            continue;
                        }
                    }
                }
            }
            syn::Item::Mod(mut item_mod) => {
                let new_scope_path =
                    scope_path.join(ScopePathComponent::Module(item_mod.ident.clone()));

                // `take` rather than a borrow, so the body can be moved into the recursive call.
                // It leaves `item_mod` intact for the diagnostic below, where it was already
                // `None`.
                if let Some((_brace, content)) = item_mod.content.take() {
                    register_impls(context, &new_scope_path, content.into_iter())?;
                } else {
                    bail!(unsupported(
                        &item_mod,
                        "external module file",
                        ErrorLevel::Detailed
                    ));
                }
            }
            _ => {}
        }
    }
    Ok(())
}
