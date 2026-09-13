use {
    crate::{
        ScopePath, bail,
        context::InterpreterContext,
        definitions::{InherentImpl, TraitImpl},
        error::{ErrorLevel, Result, unsupported},
        path_resolver::PathContext,
        scope_path::ScopePathComponent,
        type_::syn_type_to_type,
    },
    quote::ToTokens,
    std::sync::Arc,
};

/// Registers `impl` blocks, skipping the ones we can't parse yet.
///
/// The three skipped-on-error calls below discard their error, so they all ask for
/// [`ErrorLevel::Minimal`]: no message or backtrace is built for an impl we just skip.
pub fn register_impls<'a>(
    context: &mut InterpreterContext,
    scope_path: &ScopePath,
    items: impl Iterator<Item = &'a syn::Item>,
) -> Result<()> {
    for item in items {
        match item {
            syn::Item::Impl(item_impl) => {
                let impl_scope_path = scope_path.join(ScopePathComponent::impl_(item_impl));

                let self_type = match syn_type_to_type(
                    context.definitions(),
                    &impl_scope_path,
                    &item_impl.self_ty,
                    PathContext::Regular,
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
                            item_impl.clone(),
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
                            item_impl.clone(),
                            unsupported(negative, "negative impl", ErrorLevel::Minimal),
                        )?;
                        continue;
                    }

                    match TraitImpl::parse(
                        context.definitions(),
                        &impl_scope_path,
                        Arc::new(item_impl.clone()),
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
                                item_impl.clone(),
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
                        Arc::new(item_impl.clone()),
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
                                item_impl.clone(),
                                err,
                            )?;
                            continue;
                        }
                    }
                }
            }
            syn::Item::Mod(item_mod) => {
                let new_scope_path =
                    scope_path.join(ScopePathComponent::Module(item_mod.ident.clone()));

                if let Some((_brace, content)) = &item_mod.content {
                    register_impls(context, &new_scope_path, content.iter())?;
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
