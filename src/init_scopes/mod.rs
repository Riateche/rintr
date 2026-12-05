mod const_args;

pub use self::const_args::{
    prepare_const_arg, prepare_const_args_in_bounds, prepare_const_args_in_fields,
    prepare_const_args_in_generic_arguments, prepare_const_args_in_generics,
    prepare_const_args_in_path, prepare_const_args_in_pattern, prepare_const_args_in_patterns,
    prepare_const_args_in_return_type, prepare_const_args_in_signature, prepare_const_args_in_type,
};

use {
    crate::{
        bail,
        context::LoadContext,
        definitions::{
            ConstItem, ConstParameter, EnumItem, EnumVariantItem, EnumVariantValueItem,
            FunctionItem, FunctionItemKind, Parameter, StaticItem, StructItem, StructValueItem,
            TraitAliasItem, TraitItem, TraitPath, TypeAliasItem, UnionItem, impl_trait_params,
        },
        ensure,
        error::{Error, ErrorId, ErrorLevel, Result, unsupported},
        import::{Import, ImportTargetPath, ResolveState, flatten_imports},
        namespace::{
            MacroNamespaceItem, NamespaceKind, TypeNamespaceItem, TypeNamespaceItemKind,
            ValueNamespaceItem, ValueNamespaceItemKind, Visibility,
        },
        packages::ItemGraph,
        path_resolver::{PathContext, resolve_path_as_module},
        scope::{Scope, UnnamedScopeKind},
        scope_path::{EnumVariantPath, ScopePath, ScopePathComponent},
        scoped::{self, build_block, build_expr},
        type_::{LifetimeParameter, Type, TypeParameter},
    },
    std::sync::Arc,
    strum::IntoEnumIterator,
    syn::Ident,
    tracing::warn,
};

/// Assign scope paths to items and convert them to a scoped representation.
///
/// The items are taken by value: an item that is kept is moved into its namespace entry
/// rather than cloned into it, and an `impl` block is moved into the [`scoped::ImplBlock`]
/// that impl registration later reads its scope from.
pub fn init_scopes_for_items(
    context: &mut LoadContext,
    scope_path: &ScopePath,
    items: Vec<syn::Item>,
) -> Result<()> {
    for item in items {
        init_scopes_for_item(context, scope_path, item)?;
    }
    Ok(())
}

/// Initialize one item's scopes, wherever the item is declared.
///
/// An item is an item in any scope: `scope_path` is as readily a function, a block or a
/// match arm as it is a module. An `impl` found here is collected for impl registration no
/// matter which of those it sits in, which is what makes a body-local `impl` take effect.
pub fn init_scopes_for_item(
    context: &mut LoadContext,
    scope_path: &ScopePath,
    item: syn::Item,
) -> Result<()> {
    match item {
        syn::Item::Impl(item) => {
            let scope = context
                .packages
                .add_unnamed_scope(scope_path, UnnamedScopeKind::Impl)?;
            register_params(context.packages.scope_mut(&scope)?, &item.generics)?;
            // Under the impl's own scope: that is where impl registration resolves these.
            prepare_const_args_in_generics(context, &scope, &item.generics)?;
            prepare_const_args_in_type(context, &scope, &item.self_ty)?;
            if let Some((trait_path, _for)) = &item.trait_ {
                prepare_const_args_in_path(context, &scope, trait_path)?;
            }
            let mut items = scoped::AssociatedItems::default();
            for impl_item in &item.items {
                init_scopes_for_impl_item(context, &scope, impl_item, &mut items)?;
            }
            context.packages.add_pending_impl_block(
                scope_path.package_id(),
                scoped::ImplBlock {
                    syn: Arc::new(item),
                    scope,
                    items: Arc::new(items),
                },
            )
        }
        syn::Item::Mod(item) => {
            let mod_scope_path = context
                .packages
                .add_scope(scope_path, ScopePathComponent::Module(item.ident.clone()))?;
            let visibility = parse_visibility(
                ItemGraph::new(&context.packages),
                scope_path,
                &item.vis,
                ErrorLevel::Detailed,
            )?;
            context.packages.scope_mut(scope_path)?.type_namespace.add(
                &item.ident,
                TypeNamespaceItem {
                    visibility,
                    kind: TypeNamespaceItemKind::Module(mod_scope_path.clone()),
                },
            )?;
            tracing::trace!("registered mod {} in {:?}", &item.ident, scope_path);
            let Some((_brace, content)) = item.content else {
                bail!(unsupported(
                    &item.ident,
                    "external module file",
                    ErrorLevel::Detailed
                ));
            };
            init_scopes_for_items(context, &mod_scope_path, content)
        }
        item => init_scopes_for_non_impl_item(context, scope_path, &item),
    }
}

pub fn parse_visibility(
    context: ItemGraph<'_>,
    scope_path: &ScopePath,
    visibility: &syn::Visibility,
    error_level: ErrorLevel,
) -> Result<Visibility> {
    match visibility {
        syn::Visibility::Public(_) => Ok(Visibility::Public),
        syn::Visibility::Restricted(visibility) => {
            let scope = if visibility.in_token.is_none() {
                if visibility.path.is_ident("crate") {
                    scope_path.package_root()
                } else if visibility.path.is_ident("super") {
                    scope_path
                        .current_module_or_root()
                        .parent()
                        .ok_or_else(|| {
                            Error::new(
                                ErrorId::TooManySuperInPath,
                                &visibility.path,
                                "too many leading `super` keywords",
                                "too many `super`",
                                error_level,
                            )
                        })?
                } else {
                    bail!(
                        Error::new(
                            ErrorId::IncorrectVisibility,
                            &visibility.path,
                            "incorrect visibility restriction",
                            "not allowed",
                            error_level,
                        )
                        .with_spanless_detail(
                            "some possible visibility restrictions are:\n\
                        `pub(crate)`: visible only on the current crate\n\
                        `pub(super)`: visible only in the current module's parent\n\
                        `pub(in path::to::module)`: visible only on the specified path",
                        )
                    );
                }
            } else {
                let path = resolve_path_as_module(
                    context.into(),
                    scope_path,
                    &visibility.path,
                    PathContext::VisibilitySpecifier,
                    error_level,
                )?;
                if !path.is_ancestor_of(scope_path) {
                    bail!(Error::new(
                        ErrorId::VisibilityNotAncestorModule,
                        &visibility.path,
                        "visibilities can only be restricted to ancestor modules",
                        "not an ancestor module",
                        error_level,
                    ));
                }

                path
            };
            Ok(Visibility::Restricted(scope))
        }
        syn::Visibility::Inherited => {
            Ok(Visibility::Restricted(scope_path.current_module_or_root()))
        }
    }
}

fn init_scopes_for_fn(
    context: &mut LoadContext,
    parent_scope_path: &ScopePath,
    visibility: &syn::Visibility,
    item: impl Into<FunctionItemKind>,
) -> Result<ScopePath> {
    let item = item.into();
    let fn_scope_path = context.packages.add_scope(
        parent_scope_path,
        ScopePathComponent::Function(item.sig().ident.clone()),
    )?;
    let fn_scope = context.packages.scope_mut(&fn_scope_path)?;
    let RegisteredParams {
        params,
        lifetime_params,
    } = register_fn_params(fn_scope, item.sig())?;
    prepare_const_args_in_signature(context, &fn_scope_path, item.sig())?;
    let visibility = parse_visibility(
        ItemGraph::new(&context.packages),
        parent_scope_path,
        visibility,
        ErrorLevel::Detailed,
    )?;
    // The body's statements belong directly to the function scope: `syn` represents a body
    // as a block, but a block there introduces no scope of its own.
    let body = match item.block() {
        Some(block) => Some(build_block(context, &fn_scope_path, block)?),
        None => None,
    };
    context
        .packages
        .scope_mut(parent_scope_path)?
        .value_namespace
        .add(
            &item.sig().ident.clone(),
            ValueNamespaceItem {
                visibility,
                kind: ValueNamespaceItemKind::Function(FunctionItem::new(
                    fn_scope_path.clone(),
                    params,
                    lifetime_params,
                    item,
                    body,
                )),
            },
        )?;
    Ok(fn_scope_path)
}

/// Initialize the scopes of an item that impl registration never visits.
fn init_scopes_for_non_impl_item(
    context: &mut LoadContext,
    scope_path: &ScopePath,
    item: &syn::Item,
) -> Result<()> {
    match item {
        syn::Item::Const(item) => {
            // Built even for `const _`, which is nameable from nowhere and never evaluated:
            // the items declared in its initializer are declarations like any others, and
            // `const _: () = { impl .. };` is common in derive expansions.
            prepare_const_args_in_generics(context, scope_path, &item.generics)?;
            prepare_const_args_in_type(context, scope_path, &item.ty)?;
            let body = build_expr(context, scope_path, &item.expr)?;
            if item.ident != "_" {
                let visibility = parse_visibility(
                    ItemGraph::new(&context.packages),
                    scope_path,
                    &item.vis,
                    ErrorLevel::Detailed,
                )?;
                context
                    .packages
                    .scope_mut(scope_path)?
                    .value_namespace
                    .add(
                        &item.ident,
                        ValueNamespaceItem {
                            visibility,
                            kind: ValueNamespaceItemKind::Const(ConstItem::new(
                                scope_path.clone(),
                                Arc::new(item.clone()),
                                body,
                            )),
                        },
                    )?;
            }
        }
        syn::Item::Enum(item) => {
            let enum_scope_path = context
                .packages
                .add_scope(scope_path, ScopePathComponent::Type(item.ident.clone()))?;
            let enum_scope = context.packages.scope_mut(&enum_scope_path)?;
            let RegisteredParams {
                params,
                lifetime_params,
            } = register_params(enum_scope, &item.generics)?;
            prepare_const_args_in_generics(context, &enum_scope_path, &item.generics)?;
            for variant in &item.variants {
                prepare_const_args_in_fields(context, &enum_scope_path, &variant.fields)?;
            }
            let syn_generics = Arc::new(item.generics.clone());
            // Built before the item that owns them: a discriminant is analysed like a const
            // rooted in the enum's scope.
            let mut discriminants = Vec::new();
            for variant in &item.variants {
                if let Some((_eq, discriminant)) = &variant.discriminant {
                    let body = build_expr(context, &enum_scope_path, discriminant)?;
                    discriminants.push((variant.ident.clone(), body));
                }
            }
            let namespace_item = TypeNamespaceItem {
                visibility: parse_visibility(
                    ItemGraph::new(&context.packages),
                    scope_path,
                    &item.vis,
                    ErrorLevel::Detailed,
                )?,
                kind: TypeNamespaceItemKind::Enum(EnumItem::new(
                    enum_scope_path.clone(),
                    params.clone(),
                    lifetime_params,
                    item.clone(),
                    discriminants,
                )),
            };
            context
                .packages
                .scope_mut(scope_path)?
                .type_namespace
                .add(&item.ident, namespace_item)?;
            tracing::trace!("registered enum {} in {}", item.ident, scope_path);
            let enum_scope = context.packages.scope_mut(&enum_scope_path)?;
            for variant in &item.variants {
                let arc_variant = Arc::new(variant.clone());
                let item = EnumVariantItem::new(
                    EnumVariantPath {
                        enum_scope: enum_scope_path.clone(),
                        variant: variant.ident.clone(),
                    },
                    arc_variant.clone(),
                    params.clone(),
                    syn_generics.clone(),
                );
                enum_scope.type_namespace.add(
                    &variant.ident,
                    TypeNamespaceItem {
                        visibility: Visibility::Public,
                        kind: TypeNamespaceItemKind::EnumVariant(item.clone()),
                    },
                )?;
                match &variant.fields {
                    syn::Fields::Named(_) => {}
                    syn::Fields::Unnamed(_) | syn::Fields::Unit => {
                        enum_scope.value_namespace.add(
                            &variant.ident,
                            ValueNamespaceItem {
                                visibility: Visibility::Public,
                                kind: ValueNamespaceItemKind::Variant(EnumVariantValueItem::new(
                                    item,
                                )),
                            },
                        )?;
                    }
                }
            }
        }
        syn::Item::ExternCrate(item) => {
            let ident = if let Some((_, rename)) = &item.rename {
                rename.clone()
            } else {
                if item.ident == "self" {
                    bail!(Error::new(
                        ErrorId::UnnamedImport,
                        &item,
                        "`extern crate self;` requires renaming",
                        "missing `as name`",
                        ErrorLevel::Detailed,
                    ));
                }
                item.ident.clone()
            };

            let package_id = scope_path.package_id().clone();
            let target = if item.ident == "self" {
                package_id.clone()
            } else if let Some(target) = context
                .packages
                .dependencies(&package_id)?
                .get(&item.ident.to_string())
            {
                target.package_id.clone()
            } else {
                bail!(Error::new(
                    ErrorId::UnresolvedName,
                    &item.ident,
                    format!(
                        "could not find `{}` in the list of imported crates",
                        item.ident
                    ),
                    "not found",
                    ErrorLevel::Detailed,
                ));
            };

            let visibility = parse_visibility(
                ItemGraph::new(&context.packages),
                scope_path,
                &item.vis,
                ErrorLevel::Detailed,
            )?;
            context.packages.scope_mut(scope_path)?.type_namespace.add(
                &ident,
                TypeNamespaceItem {
                    visibility,
                    kind: TypeNamespaceItemKind::ExternCrate(target.clone()),
                },
            )?;

            if scope_path.is_package_root() {
                context
                    .packages
                    .add_extern_prelude_item(&package_id, ident, target)?;
            }
        }
        syn::Item::Fn(item) => {
            init_scopes_for_fn(context, scope_path, &item.vis, Arc::new(item.clone()))?;
        }
        syn::Item::ForeignMod(item) => {
            // `extern {}` block doesn't introduce a new scope. Imports are not allowed inside it,
            // and all declared items become immediately available in the parent scope.
            for item in &item.items {
                match item {
                    syn::ForeignItem::Fn(item) => {
                        init_scopes_for_fn(context, scope_path, &item.vis, Arc::new(item.clone()))?;
                    }
                    syn::ForeignItem::Static(_) | syn::ForeignItem::Type(_) => {
                        // Not supported yet.
                    }
                    syn::ForeignItem::Macro(_) | syn::ForeignItem::Verbatim(_) | _ => {}
                }
            }
        }
        syn::Item::Macro(macro_item) => {
            if let Some(ident) = &macro_item.ident {
                let namespace_item = MacroNamespaceItem {
                    visibility: Visibility::Restricted(scope_path.clone()),
                    is_macro_rules_item: true,
                    parent_scope: scope_path.clone(),
                    ident: ident.clone(),
                };
                context
                    .packages
                    .scope_mut(scope_path)?
                    .macro_namespace
                    .add(ident, namespace_item.clone())?;

                if macro_item
                    .attrs
                    .iter()
                    .any(|attr| attr.path().is_ident("macro_export"))
                {
                    let package_root_path = scope_path.package_root();
                    context
                        .packages
                        .scope_mut(&package_root_path)?
                        .macro_namespace
                        .add(
                            ident,
                            MacroNamespaceItem {
                                visibility: Visibility::Public,
                                is_macro_rules_item: false,
                                parent_scope: scope_path.clone(),
                                ident: ident.clone(),
                            },
                        )?;
                    tracing::trace!(
                        "registered macro_rules macro {} in {}",
                        ident,
                        package_root_path
                    );
                }
            }
        }
        syn::Item::Static(item) => {
            let visibility = parse_visibility(
                ItemGraph::new(&context.packages),
                scope_path,
                &item.vis,
                ErrorLevel::Detailed,
            )?;
            prepare_const_args_in_type(context, scope_path, &item.ty)?;
            let body = build_expr(context, scope_path, &item.expr)?;
            context
                .packages
                .scope_mut(scope_path)?
                .value_namespace
                .add(
                    &item.ident,
                    ValueNamespaceItem {
                        visibility,
                        kind: ValueNamespaceItemKind::Static(StaticItem::new(
                            scope_path.clone(),
                            item.clone(),
                            body,
                        )),
                    },
                )?;
        }
        syn::Item::Struct(item) => {
            let struct_scope_path = context
                .packages
                .add_scope(scope_path, ScopePathComponent::Type(item.ident.clone()))?;
            let RegisteredParams {
                params,
                lifetime_params,
            } = register_params(
                context.packages.scope_mut(&struct_scope_path)?,
                &item.generics,
            )?;
            prepare_const_args_in_generics(context, &struct_scope_path, &item.generics)?;
            prepare_const_args_in_fields(context, &struct_scope_path, &item.fields)?;
            let visibility = parse_visibility(
                ItemGraph::new(&context.packages),
                scope_path,
                &item.vis,
                ErrorLevel::Detailed,
            )?;
            let scope = context.packages.scope_mut(scope_path)?;
            let arc_item = Arc::new(item.clone());
            scope.type_namespace.add(
                &item.ident,
                TypeNamespaceItem {
                    visibility: visibility.clone(),
                    kind: TypeNamespaceItemKind::Struct(StructItem::new(
                        struct_scope_path.clone(),
                        params.clone(),
                        lifetime_params,
                        arc_item.clone(),
                    )),
                },
            )?;
            match &item.fields {
                syn::Fields::Named(_) => {}
                syn::Fields::Unnamed(_) | syn::Fields::Unit => {
                    scope.value_namespace.add(
                        &item.ident,
                        ValueNamespaceItem {
                            visibility,
                            kind: ValueNamespaceItemKind::Struct(StructValueItem::new(
                                struct_scope_path,
                                arc_item,
                                params.clone(),
                            )),
                        },
                    )?;
                }
            }
        }
        syn::Item::Trait(item) => {
            let trait_scope_path = context
                .packages
                .add_scope(scope_path, ScopePathComponent::Trait(item.ident.clone()))?;
            let visibility = parse_visibility(
                ItemGraph::new(&context.packages),
                scope_path,
                &item.vis,
                ErrorLevel::Detailed,
            )?;
            let RegisteredParams {
                params: generics,
                lifetime_params,
            } = register_params(
                context.packages.scope_mut(&trait_scope_path)?,
                &item.generics,
            )?;
            prepare_const_args_in_generics(context, &trait_scope_path, &item.generics)?;
            prepare_const_args_in_bounds(context, &trait_scope_path, &item.supertraits)?;
            let trait_path = TraitPath {
                parent_scope_path: scope_path.clone(),
                ident: item.ident.clone(),
            };
            let mut scoped_items = scoped::AssociatedItems::default();
            for item in &item.items {
                match item {
                    syn::TraitItem::Const(item) => {
                        prepare_const_args_in_generics(context, &trait_scope_path, &item.generics)?;
                        prepare_const_args_in_type(context, &trait_scope_path, &item.ty)?;
                        if let Some((_eq, default)) = &item.default {
                            let body = build_expr(context, &trait_scope_path, default)?;
                            scoped_items.add_const(item.ident.clone(), body);
                        }
                    }
                    syn::TraitItem::Fn(item) => {
                        let fn_scope_path = context.packages.add_scope(
                            &trait_scope_path,
                            ScopePathComponent::Function(item.sig.ident.clone()),
                        )?;
                        let fn_scope = context.packages.scope_mut(&fn_scope_path)?;
                        register_fn_params(fn_scope, &item.sig)?;
                        prepare_const_args_in_signature(context, &fn_scope_path, &item.sig)?;
                        let body = match &item.default {
                            Some(default) => Some(build_block(context, &fn_scope_path, default)?),
                            None => None,
                        };
                        scoped_items.add_fn(item.sig.ident.clone(), fn_scope_path, body);
                    }
                    syn::TraitItem::Type(item) => {
                        let type_scope_path = context.packages.add_scope(
                            &trait_scope_path,
                            ScopePathComponent::Type(item.ident.clone()),
                        )?;
                        let type_scope = context.packages.scope_mut(&type_scope_path)?;
                        register_params(type_scope, &item.generics)?;
                        prepare_const_args_in_generics(context, &type_scope_path, &item.generics)?;
                        prepare_const_args_in_bounds(context, &type_scope_path, &item.bounds)?;
                        if let Some((_eq, default)) = &item.default {
                            prepare_const_args_in_type(context, &type_scope_path, default)?;
                        }
                    }
                    syn::TraitItem::Macro(_) | syn::TraitItem::Verbatim(_) | _ => {}
                }
            }
            context.packages.scope_mut(scope_path)?.type_namespace.add(
                &item.ident,
                TypeNamespaceItem {
                    visibility,
                    kind: TypeNamespaceItemKind::Trait(TraitItem::new(
                        trait_path,
                        generics,
                        lifetime_params,
                        item.clone(),
                        scoped_items,
                    )),
                },
            )?;
            tracing::trace!("registered trait {} in {}", item.ident, scope_path);
        }
        syn::Item::TraitAlias(item) => {
            // Nightly only.
            //
            // The alias gets a scope of its own, as a trait does: it declares an implicit
            // `Self` and may declare generic parameters, and the bounds it names are
            // resolved there.
            let trait_alias_scope_path = context
                .packages
                .add_scope(scope_path, ScopePathComponent::Trait(item.ident.clone()))?;
            let RegisteredParams {
                params,
                lifetime_params,
            } = register_params(
                context.packages.scope_mut(&trait_alias_scope_path)?,
                &item.generics,
            )?;
            prepare_const_args_in_generics(context, &trait_alias_scope_path, &item.generics)?;
            prepare_const_args_in_bounds(context, &trait_alias_scope_path, &item.bounds)?;
            let visibility = parse_visibility(
                ItemGraph::new(&context.packages),
                scope_path,
                &item.vis,
                ErrorLevel::Detailed,
            )?;
            context.packages.scope_mut(scope_path)?.type_namespace.add(
                &item.ident,
                TypeNamespaceItem {
                    visibility,
                    kind: TypeNamespaceItemKind::TraitAlias(TraitAliasItem::new(
                        trait_alias_scope_path,
                        params,
                        lifetime_params,
                        Arc::new(item.clone()),
                    )),
                },
            )?;
            tracing::trace!("registered trait alias {} in {}", item.ident, scope_path);
        }
        syn::Item::Type(item) => {
            let type_alias_scope_path = context
                .packages
                .add_scope(scope_path, ScopePathComponent::Type(item.ident.clone()))?;
            let visibility = parse_visibility(
                ItemGraph::new(&context.packages),
                scope_path,
                &item.vis,
                ErrorLevel::Detailed,
            )?;
            let RegisteredParams {
                params: type_params,
                lifetime_params,
            } = register_params(
                context.packages.scope_mut(&type_alias_scope_path)?,
                &item.generics,
            )?;
            prepare_const_args_in_generics(context, &type_alias_scope_path, &item.generics)?;
            prepare_const_args_in_type(context, &type_alias_scope_path, &item.ty)?;
            let item = TypeAliasItem::new(
                type_alias_scope_path.clone(),
                type_params,
                lifetime_params,
                Arc::new(item.clone()),
            );
            context.packages.scope_mut(scope_path)?.type_namespace.add(
                &item.ident().clone(),
                TypeNamespaceItem {
                    visibility,
                    kind: TypeNamespaceItemKind::TypeAlias(item),
                },
            )?;
        }
        syn::Item::Union(item) => {
            let union_scope_path = context
                .packages
                .add_scope(scope_path, ScopePathComponent::Type(item.ident.clone()))?;
            let RegisteredParams {
                params,
                lifetime_params,
            } = register_params(
                context.packages.scope_mut(&union_scope_path)?,
                &item.generics,
            )?;
            prepare_const_args_in_generics(context, &union_scope_path, &item.generics)?;
            prepare_const_args_in_fields(context, &union_scope_path, &item.fields.named)?;
            let visibility = parse_visibility(
                ItemGraph::new(&context.packages),
                scope_path,
                &item.vis,
                ErrorLevel::Detailed,
            )?;
            let scope = context.packages.scope_mut(scope_path)?;
            scope.type_namespace.add(
                &item.ident,
                TypeNamespaceItem {
                    visibility,
                    kind: TypeNamespaceItemKind::Union(UnionItem::new(
                        union_scope_path,
                        params,
                        lifetime_params,
                        Arc::new(item.clone()),
                    )),
                },
            )?;
            // Unions always have named fields, so they do not appear in value namespace.
        }
        syn::Item::Use(item) => {
            let prefix = ImportTargetPath {
                starts_with_colon: item.leading_colon.is_some(),
                segments: Vec::new(),
                glob: None,
            };
            let visibility = parse_visibility(
                ItemGraph::new(&context.packages),
                scope_path,
                &item.vis,
                ErrorLevel::Detailed,
            )?;
            let parsed_imports = flatten_imports(&item.tree, false, &visibility, &prefix)?;

            let scope = context.packages.scope_mut(scope_path)?;
            let import_count_before = scope.imports.imports.len();
            for import in parsed_imports {
                let ident = import.import_as().cloned();

                let resolve_state = if import.only_type_namespace() {
                    [(NamespaceKind::Type, ResolveState::Unknown)]
                        .into_iter()
                        .collect()
                } else {
                    NamespaceKind::iter()
                        .map(|namespace| (namespace, ResolveState::Unknown))
                        .collect()
                };
                scope.imports.imports.push(Import {
                    visibility: import.visibility().clone(),
                    target: import.path().clone(),
                    ident,
                    resolve_state,
                });
            }
            // Drives the import fixpoint; see `Package::pending_import_scopes`.
            let gained_imports = scope.imports.imports.len() > import_count_before;
            if gained_imports {
                context
                    .packages
                    .package_mut(scope_path.package_id())?
                    .add_pending_import_scope(scope_path.clone());
            }
        }
        syn::Item::Macro2(item) => {
            let visibility = parse_visibility(
                ItemGraph::new(&context.packages),
                scope_path,
                &item.vis,
                ErrorLevel::Detailed,
            )?;
            tracing::trace!("registering macro {} in {}", item.ident, scope_path);
            context
                .packages
                .scope_mut(scope_path)?
                .macro_namespace
                .add(
                    &item.ident,
                    MacroNamespaceItem {
                        visibility,
                        is_macro_rules_item: false,
                        parent_scope: scope_path.clone(),
                        ident: item.ident.clone(),
                    },
                )?;
        }
        other => warn!(?other, "unknown item"),
    }
    Ok(())
}

fn init_scopes_for_impl_item(
    context: &mut LoadContext,
    scope_path: &ScopePath,
    item: &syn::ImplItem,
    items: &mut scoped::AssociatedItems,
) -> Result<()> {
    match item {
        syn::ImplItem::Const(item) => {
            if item.ident == "_" {
                bail!(Error::new(
                    ErrorId::UnnamedConst,
                    &item.ident,
                    "`const` items in this context need a name",
                    "`_` is not a valid name for this `const` item",
                    ErrorLevel::Detailed,
                ));
            }

            prepare_const_args_in_generics(context, scope_path, &item.generics)?;
            prepare_const_args_in_type(context, scope_path, &item.ty)?;
            let body = build_expr(context, scope_path, &item.expr)?;
            items.add_const(item.ident.clone(), body);
        }
        syn::ImplItem::Fn(item) => {
            let fn_scope_path = context.packages.add_scope(
                scope_path,
                ScopePathComponent::Function(item.sig.ident.clone()),
            )?;
            register_fn_params(context.packages.scope_mut(&fn_scope_path)?, &item.sig)?;
            prepare_const_args_in_signature(context, &fn_scope_path, &item.sig)?;
            let body = build_block(context, &fn_scope_path, &item.block)?;
            items.add_fn(item.sig.ident.clone(), fn_scope_path, Some(body));
        }
        syn::ImplItem::Type(item) => {
            let type_scope_path = context
                .packages
                .add_scope(scope_path, ScopePathComponent::Type(item.ident.clone()))?;
            let type_scope = context.packages.scope_mut(&type_scope_path)?;
            register_params(type_scope, &item.generics)?;
            prepare_const_args_in_generics(context, &type_scope_path, &item.generics)?;
            prepare_const_args_in_type(context, &type_scope_path, &item.ty)?;
        }
        syn::ImplItem::Macro(_) | syn::ImplItem::Verbatim(_) => {}
        other => warn!(?other, "unknown item"),
    }
    Ok(())
}

/// Register the generic parameters of a function scope.
///
/// A function has the parameters written in its angle brackets, and one more for each of
/// its `impl Trait` arguments -- see [`impl_trait_params`]. The latter come last, after
/// every parameter a caller can name.
fn register_fn_params(scope: &mut Scope, signature: &syn::Signature) -> Result<RegisteredParams> {
    let mut registered = register_params(scope, &signature.generics)?;
    registered
        .params
        .extend(impl_trait_params(&scope.path, signature));
    scope.params = registered.params.clone();
    Ok(registered)
}

/// The generic parameters a declaration introduces.
struct RegisteredParams {
    /// The type and const parameters.
    params: Vec<Parameter>,
    lifetime_params: Vec<LifetimeParameter>,
}

fn register_params(scope: &mut Scope, generics: &syn::Generics) -> Result<RegisteredParams> {
    ensure!(
        scope.params.is_empty(),
        ErrorLevel::Detailed,
        "params already registered for this scope"
    );
    let mut output = Vec::<Parameter>::new();
    if let Some(ScopePathComponent::Trait(ident)) = scope.path.last() {
        let param = TypeParameter::new(
            scope.path.clone(),
            Ident::new("Self", ident.span().clone()),
            None,
        );
        output.push(param.clone().into());
        scope.self_type = Some(Type::Parameter(param));
    }
    for param in &generics.params {
        match param {
            syn::GenericParam::Lifetime(param) => {
                scope.lifetime_params.push(LifetimeParameter::new(
                    scope.path.clone(),
                    param.lifetime.ident.clone(),
                ));
            }
            syn::GenericParam::Type(param) => {
                let param = TypeParameter::new(
                    scope.path.clone(),
                    param.ident.clone(),
                    param.default.as_ref().map(|(_eq, default)| default.clone()),
                );
                output.push(param.into());
            }
            syn::GenericParam::Const(param) => {
                let param = ConstParameter::new(
                    scope.path.clone(),
                    param.ident.clone(),
                    param.ty.clone(),
                    param.default.as_ref().map(|(_eq, default)| default.clone()),
                );
                output.push(param.into());
            }
        }
    }
    scope.params = output.clone();
    Ok(RegisteredParams {
        params: output,
        lifetime_params: scope.lifetime_params.clone(),
    })
}
