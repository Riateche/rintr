use {
    crate::{
        ScopePath,
        context::InterpreterContext,
        definitions::{
            ConstItem, ConstItemKind, InherentImplItem, InherentImplItemKind, MethodItem, TraitImpl,
        },
        error::unsupported,
        executor::{init_scopes::parse_visibility, syn_type_to_type},
        name_resolver::PathContext,
        scope_path::ScopePathComponent,
    },
    anyhow::bail,
    quote::ToTokens,
    std::sync::Arc,
};

pub fn register_impls<'a>(
    context: &mut InterpreterContext,
    scope_path: &ScopePath,
    items: impl Iterator<Item = &'a syn::Item>,
) -> anyhow::Result<()> {
    for item in items {
        match item {
            syn::Item::Impl(item_impl) => {
                let impl_scope_path = scope_path.join(ScopePathComponent::impl_(item_impl));

                let self_type = match syn_type_to_type(
                    context,
                    &impl_scope_path,
                    &item_impl.self_ty,
                    PathContext::Declaration,
                ) {
                    Ok(t) => t,
                    Err(err) => {
                        tracing::trace!(
                            "skipping impl for unsupported type: {:?} (error: {})",
                            &item_impl.self_ty.to_token_stream(),
                            err
                        );
                        continue;
                    }
                };
                context.scopes.get_mut(&impl_scope_path)?.self_type = Some(self_type.clone());

                if let Some((negative, _trait_path, _for)) = &item_impl.trait_ {
                    if negative.is_some() {
                        continue; // unsupported for now
                    }

                    match TraitImpl::parse(context, &impl_scope_path, Arc::new(item_impl.clone())) {
                        Ok(trait_impl) => {
                            context
                                .scopes
                                .add_trait_impl(impl_scope_path.package_id(), trait_impl)?;
                        }
                        Err(err) => {
                            tracing::trace!(
                                "skipping impl for unsupported type: {:?} (error: {})",
                                &item_impl.self_ty.to_token_stream(),
                                err
                            );
                            continue;
                        }
                    }
                } else {
                    let impl_generics = context.scopes.get(&impl_scope_path)?.generics.clone();

                    // Not trait impl, just regular impl.
                    for impl_item in &item_impl.items {
                        match impl_item {
                            syn::ImplItem::Fn(impl_item_fn) => {
                                // let impl_fn_scope = impl_scope_path.join(
                                //     ScopePathComponent::Function(impl_item_fn.sig.ident.clone()),
                                // );
                                //let generics = context.scopes.get(&impl_fn_scope)?.generics.clone();
                                let visibility =
                                    parse_visibility(context, scope_path, &impl_item_fn.vis)?;
                                let method = MethodItem::new(
                                    impl_scope_path.clone(),
                                    &item_impl.generics,
                                    self_type.clone(),
                                    impl_item_fn.clone(),
                                );
                                context.scopes.add_impl_item(
                                    scope_path.package_id(),
                                    InherentImplItem {
                                        visibility,
                                        impl_generics: impl_generics.clone(),
                                        self_type: self_type.clone(),
                                        kind: InherentImplItemKind::Method(method),
                                    },
                                )?;
                            }
                            syn::ImplItem::Const(impl_item_const) => {
                                let visibility =
                                    parse_visibility(context, scope_path, &impl_item_const.vis)?;
                                let item = ConstItem::new(
                                    impl_scope_path.clone(),
                                    ConstItemKind::Impl {
                                        item: Arc::new(impl_item_const.clone()),
                                    },
                                );
                                context.scopes.add_impl_item(
                                    impl_scope_path.package_id(),
                                    InherentImplItem {
                                        visibility,
                                        impl_generics: impl_generics.clone(),
                                        self_type: self_type.clone(),
                                        kind: InherentImplItemKind::Const(item),
                                    },
                                )?;
                            }

                            _ => {
                                bail!(unsupported(impl_item, "non-fn impl item"));
                            }
                        };
                    }
                }
            }
            syn::Item::Mod(item_mod) => {
                let new_scope_path =
                    scope_path.join(ScopePathComponent::Module(item_mod.ident.clone()));

                if let Some((_brace, content)) = &item_mod.content {
                    register_impls(context, &new_scope_path, content.iter())?;
                } else {
                    bail!(unsupported(&item_mod, "external module file"));
                }
            }
            _ => {}
        }
    }
    Ok(())
}
