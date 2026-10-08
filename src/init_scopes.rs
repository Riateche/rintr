use {
    crate::{
        bail,
        context::InterpreterContext,
        definitions::{
            ConstItem, ConstParameter, EnumItem, EnumVariantItem, EnumVariantValueItem,
            FunctionItem, FunctionItemKind, Parameter, StaticItem, StructItem, StructValueItem,
            TraitAliasItem, TraitItem, TraitPath, TypeAliasItem, impl_trait_params,
        },
        ensure,
        error::{Error, ErrorId, ErrorLevel, Result},
        import::{Import, ImportTargetPath, ResolveState, flatten_imports},
        namespace::{
            MacroNamespaceItem, NamespaceKind, TypeNamespaceItem, TypeNamespaceItemKind,
            ValueNamespaceItem, ValueNamespaceItemKind, Visibility,
        },
        packages::ItemGraph,
        parser::{ItemFnNoBody, NightlyMacroItem},
        path_resolver::{PathContext, resolve_path_as_module},
        scope::Scope,
        scope_path::{EnumVariantPath, ScopePath, ScopePathComponent},
        type_::{Type, TypeParameter},
    },
    std::sync::Arc,
    strum::IntoEnumIterator,
    syn::Ident,
    tracing::warn,
};

pub fn init_scopes_for_items(
    context: &mut InterpreterContext,
    scope_path: &ScopePath,
    items: &[syn::Item],
) -> Result<()> {
    for item in items {
        init_scopes_for_item(context, scope_path, item)?;
    }
    Ok(())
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
                    scope_path.parent().ok_or_else(|| {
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
    context: &mut InterpreterContext,
    parent_scope_path: &ScopePath,
    visibility: &syn::Visibility,
    item: impl Into<FunctionItemKind>,
) -> Result<ScopePath> {
    let item = item.into();
    let fn_scope_path = context.scopes.add_scope(
        parent_scope_path,
        ScopePathComponent::Function(item.sig().ident.clone()),
    )?;
    let fn_scope = context.scopes.scope_mut(&fn_scope_path)?;
    let params = register_fn_params(fn_scope, item.sig())?;
    let visibility = parse_visibility(
        ItemGraph::new(&context.scopes),
        parent_scope_path,
        visibility,
        ErrorLevel::Detailed,
    )?;
    context
        .scopes
        .scope_mut(parent_scope_path)?
        .value_namespace
        .add(
            &item.sig().ident.clone(),
            ValueNamespaceItem {
                visibility,
                kind: ValueNamespaceItemKind::Function(FunctionItem::new(
                    fn_scope_path.clone(),
                    params,
                    item,
                )),
            },
        )?;
    Ok(fn_scope_path)
}

fn init_scopes_for_item(
    context: &mut InterpreterContext,
    scope_path: &ScopePath,
    item: &syn::Item,
) -> Result<()> {
    match item {
        syn::Item::Const(item) => {
            if item.ident != "_" {
                let visibility = parse_visibility(
                    ItemGraph::new(&context.scopes),
                    scope_path,
                    &item.vis,
                    ErrorLevel::Detailed,
                )?;
                context.scopes.scope_mut(scope_path)?.value_namespace.add(
                    &item.ident,
                    ValueNamespaceItem {
                        visibility,
                        kind: ValueNamespaceItemKind::Const(ConstItem::new(
                            scope_path.clone(),
                            Arc::new(item.clone()),
                        )),
                    },
                )?;
            }
            init_scopes_for_expr(context, scope_path, &item.expr)?;
        }
        syn::Item::Enum(item) => {
            let enum_scope_path = context
                .scopes
                .add_scope(scope_path, ScopePathComponent::Type(item.ident.clone()))?;
            let enum_scope = context.scopes.scope_mut(&enum_scope_path)?;
            let params = register_params(enum_scope, &item.generics)?;
            let syn_generics = Arc::new(item.generics.clone());
            let namespace_item = TypeNamespaceItem {
                visibility: parse_visibility(
                    ItemGraph::new(&context.scopes),
                    scope_path,
                    &item.vis,
                    ErrorLevel::Detailed,
                )?,
                kind: TypeNamespaceItemKind::Enum(EnumItem::new(
                    enum_scope_path.clone(),
                    params.clone(),
                    item.clone(),
                )),
            };
            context
                .scopes
                .scope_mut(scope_path)?
                .type_namespace
                .add(&item.ident, namespace_item)?;
            tracing::trace!("registered enum {} in {}", item.ident, scope_path);
            let enum_scope = context.scopes.scope_mut(&enum_scope_path)?;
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
                .scopes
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
                ItemGraph::new(&context.scopes),
                scope_path,
                &item.vis,
                ErrorLevel::Detailed,
            )?;
            context.scopes.scope_mut(scope_path)?.type_namespace.add(
                &ident,
                TypeNamespaceItem {
                    visibility,
                    kind: TypeNamespaceItemKind::ExternCrate(target.clone()),
                },
            )?;

            if scope_path.is_package_root() {
                context
                    .scopes
                    .add_extern_prelude_item(&package_id, ident, target)?;
            }
        }
        syn::Item::Fn(item) => {
            let fn_scope_path =
                init_scopes_for_fn(context, scope_path, &item.vis, Arc::new(item.clone()))?;

            for statement in &item.block.stmts {
                init_scopes_for_statement(context, &fn_scope_path, statement)?;
            }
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
        syn::Item::Impl(item) => {
            let impl_scope_path = context
                .scopes
                .add_scope(scope_path, ScopePathComponent::impl_(item))?;
            register_params(context.scopes.scope_mut(&impl_scope_path)?, &item.generics)?;
            for item in &item.items {
                init_scopes_for_impl_item(context, &impl_scope_path, item)?;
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
                    .scopes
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
                        .scopes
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
        syn::Item::Mod(item) => {
            let mod_scope_path = context
                .scopes
                .add_scope(scope_path, ScopePathComponent::Module(item.ident.clone()))?;
            let visibility = parse_visibility(
                ItemGraph::new(&context.scopes),
                scope_path,
                &item.vis,
                ErrorLevel::Detailed,
            )?;
            context.scopes.scope_mut(scope_path)?.type_namespace.add(
                &item.ident,
                TypeNamespaceItem {
                    visibility,
                    kind: TypeNamespaceItemKind::Module(mod_scope_path.clone()),
                },
            )?;
            tracing::trace!("registered mod {} in {:?}", &item.ident, scope_path);
            if let Some((_, content)) = &item.content {
                init_scopes_for_items(context, &mod_scope_path, content)?;
            }
        }
        syn::Item::Static(item) => {
            let visibility = parse_visibility(
                ItemGraph::new(&context.scopes),
                scope_path,
                &item.vis,
                ErrorLevel::Detailed,
            )?;
            context.scopes.scope_mut(scope_path)?.value_namespace.add(
                &item.ident,
                ValueNamespaceItem {
                    visibility,
                    kind: ValueNamespaceItemKind::Static(StaticItem::new(
                        scope_path.clone(),
                        item.clone(),
                    )),
                },
            )?;
            init_scopes_for_expr(context, scope_path, &item.expr)?;
        }
        syn::Item::Struct(item) => {
            let struct_scope_path = context
                .scopes
                .add_scope(scope_path, ScopePathComponent::Type(item.ident.clone()))?;
            let generics = register_params(
                context.scopes.scope_mut(&struct_scope_path)?,
                &item.generics,
            )?;
            let visibility = parse_visibility(
                ItemGraph::new(&context.scopes),
                scope_path,
                &item.vis,
                ErrorLevel::Detailed,
            )?;
            let scope = context.scopes.scope_mut(scope_path)?;
            let arc_item = Arc::new(item.clone());
            scope.type_namespace.add(
                &item.ident,
                TypeNamespaceItem {
                    visibility: visibility.clone(),
                    kind: TypeNamespaceItemKind::Struct(StructItem::new(
                        struct_scope_path.clone(),
                        generics.clone(),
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
                                generics.clone(),
                            )),
                        },
                    )?;
                }
            }
        }
        syn::Item::Trait(item) => {
            let trait_scope_path = context
                .scopes
                .add_scope(scope_path, ScopePathComponent::Trait(item.ident.clone()))?;
            let visibility = parse_visibility(
                ItemGraph::new(&context.scopes),
                scope_path,
                &item.vis,
                ErrorLevel::Detailed,
            )?;
            let generics =
                register_params(context.scopes.scope_mut(&trait_scope_path)?, &item.generics)?;
            let trait_path = TraitPath {
                parent_scope_path: scope_path.clone(),
                ident: item.ident.clone(),
            };
            context.scopes.scope_mut(scope_path)?.type_namespace.add(
                &item.ident,
                TypeNamespaceItem {
                    visibility,
                    kind: TypeNamespaceItemKind::Trait(TraitItem::new(
                        trait_path,
                        generics,
                        item.clone(),
                    )),
                },
            )?;
            tracing::trace!("registered trait {} in {}", item.ident, scope_path);
            for item in &item.items {
                match item {
                    syn::TraitItem::Const(item) => {
                        if let Some((_eq, default)) = &item.default {
                            init_scopes_for_expr(context, &trait_scope_path, default)?;
                        }
                    }
                    syn::TraitItem::Fn(item) => {
                        let fn_scope_path = context.scopes.add_scope(
                            &trait_scope_path,
                            ScopePathComponent::Function(item.sig.ident.clone()),
                        )?;
                        let fn_scope = context.scopes.scope_mut(&fn_scope_path)?;
                        register_fn_params(fn_scope, &item.sig)?;
                        if let Some(default) = &item.default {
                            for statement in &default.stmts {
                                init_scopes_for_statement(context, &fn_scope_path, statement)?;
                            }
                        }
                    }
                    syn::TraitItem::Type(item) => {
                        let type_scope_path = context.scopes.add_scope(
                            &trait_scope_path,
                            ScopePathComponent::Type(item.ident.clone()),
                        )?;
                        let type_scope = context.scopes.scope_mut(&type_scope_path)?;
                        register_params(type_scope, &item.generics)?;
                    }
                    syn::TraitItem::Macro(_) | syn::TraitItem::Verbatim(_) | _ => {}
                }
            }
        }
        syn::Item::TraitAlias(item) => {
            // Nightly only.
            //
            // The alias gets a scope of its own, as a trait does: it declares an implicit
            // `Self` and may declare generic parameters, and the bounds it names are
            // resolved there.
            let trait_alias_scope_path = context
                .scopes
                .add_scope(scope_path, ScopePathComponent::Trait(item.ident.clone()))?;
            let params = register_params(
                context.scopes.scope_mut(&trait_alias_scope_path)?,
                &item.generics,
            )?;
            let visibility = parse_visibility(
                ItemGraph::new(&context.scopes),
                scope_path,
                &item.vis,
                ErrorLevel::Detailed,
            )?;
            context.scopes.scope_mut(scope_path)?.type_namespace.add(
                &item.ident,
                TypeNamespaceItem {
                    visibility,
                    kind: TypeNamespaceItemKind::TraitAlias(TraitAliasItem::new(
                        trait_alias_scope_path,
                        params,
                        Arc::new(item.clone()),
                    )),
                },
            )?;
            tracing::trace!("registered trait alias {} in {}", item.ident, scope_path);
        }
        syn::Item::Type(item) => {
            let type_alias_scope_path = context
                .scopes
                .add_scope(scope_path, ScopePathComponent::Type(item.ident.clone()))?;
            let visibility = parse_visibility(
                ItemGraph::new(&context.scopes),
                scope_path,
                &item.vis,
                ErrorLevel::Detailed,
            )?;
            let type_params = register_params(
                context.scopes.scope_mut(&type_alias_scope_path)?,
                &item.generics,
            )?;
            let item = TypeAliasItem::new(
                type_alias_scope_path.clone(),
                type_params,
                Arc::new(item.clone()),
            );
            context.scopes.scope_mut(scope_path)?.type_namespace.add(
                &item.ident().clone(),
                TypeNamespaceItem {
                    visibility,
                    kind: TypeNamespaceItemKind::TypeAlias(item),
                },
            )?;
        }
        syn::Item::Union(item) => {
            let union_scope_path = context
                .scopes
                .add_scope(scope_path, ScopePathComponent::Type(item.ident.clone()))?;
            let visibility = parse_visibility(
                ItemGraph::new(&context.scopes),
                scope_path,
                &item.vis,
                ErrorLevel::Detailed,
            )?;
            let scope = context.scopes.scope_mut(scope_path)?;
            scope.type_namespace.add(
                &item.ident,
                TypeNamespaceItem {
                    visibility: visibility.clone(),
                    kind: TypeNamespaceItemKind::Union(union_scope_path.clone()),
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
                ItemGraph::new(&context.scopes),
                scope_path,
                &item.vis,
                ErrorLevel::Detailed,
            )?;
            let parsed_imports = flatten_imports(&item.tree, false, &visibility, &prefix)?;

            let scope = context.scopes.scope_mut(scope_path)?;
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
                    .scopes
                    .package_mut(scope_path.package_id())?
                    .add_pending_import_scope(scope_path.clone());
            }
        }
        syn::Item::Verbatim(tokens) => {
            if let Ok(macro_item) = syn::parse2::<NightlyMacroItem>(tokens.clone()) {
                let visibility = parse_visibility(
                    ItemGraph::new(&context.scopes),
                    scope_path,
                    &macro_item.vis,
                    ErrorLevel::Detailed,
                )?;
                tracing::trace!("registering macro {} in {}", macro_item.ident, scope_path);
                context.scopes.scope_mut(scope_path)?.macro_namespace.add(
                    &macro_item.ident,
                    MacroNamespaceItem {
                        visibility,
                        is_macro_rules_item: false,
                        parent_scope: scope_path.clone(),
                        ident: macro_item.ident.clone(),
                    },
                )?;
            } else if let Ok(fn_no_body) = syn::parse2::<ItemFnNoBody>(tokens.clone()) {
                let fn_scope_path = context.scopes.add_scope(
                    scope_path,
                    ScopePathComponent::Function(fn_no_body.sig.ident.clone()),
                )?;
                let generics =
                    register_fn_params(context.scopes.scope_mut(&fn_scope_path)?, &fn_no_body.sig)?;
                let visibility = parse_visibility(
                    ItemGraph::new(&context.scopes),
                    scope_path,
                    &fn_no_body.vis,
                    ErrorLevel::Detailed,
                )?;
                context.scopes.scope_mut(scope_path)?.value_namespace.add(
                    &fn_no_body.sig.ident,
                    ValueNamespaceItem {
                        visibility,
                        kind: ValueNamespaceItemKind::Function(FunctionItem::new(
                            fn_scope_path,
                            generics,
                            Arc::new(fn_no_body.clone()),
                        )),
                    },
                )?;
            }
        }
        other => warn!(?other, "unknown item"),
    }
    Ok(())
}

fn init_scopes_for_expr(
    context: &mut InterpreterContext,
    scope_path: &ScopePath,
    expr: &syn::Expr,
) -> Result<()> {
    match expr {
        syn::Expr::Array(expr) => {
            for expr in &expr.elems {
                init_scopes_for_expr(context, scope_path, expr)?;
            }
        }
        syn::Expr::Assign(expr) => {
            for expr in [&expr.left, &expr.right] {
                init_scopes_for_expr(context, scope_path, expr)?;
            }
        }
        syn::Expr::Async(expr) => {
            init_scopes_for_block(context, scope_path, &expr.block)?;
        }
        syn::Expr::Await(expr) => {
            init_scopes_for_expr(context, scope_path, &expr.base)?;
        }
        syn::Expr::Binary(expr) => {
            for expr in [&expr.left, &expr.right] {
                init_scopes_for_expr(context, scope_path, expr)?;
            }
        }
        syn::Expr::Block(expr) => {
            init_scopes_for_block(context, scope_path, &expr.block)?;
        }
        syn::Expr::Break(expr) => {
            if let Some(expr) = &expr.expr {
                init_scopes_for_expr(context, scope_path, expr)?;
            }
        }
        syn::Expr::Call(expr) => {
            init_scopes_for_expr(context, scope_path, &expr.func)?;
            for arg in &expr.args {
                init_scopes_for_expr(context, scope_path, arg)?;
            }
        }
        syn::Expr::Cast(expr) => {
            init_scopes_for_expr(context, scope_path, &expr.expr)?;
        }
        syn::Expr::Closure(expr) => {
            let closure_scope_path = context
                .scopes
                .add_scope(scope_path, ScopePathComponent::closure(expr))?;
            init_scopes_for_expr(context, &closure_scope_path, &expr.body)?;
        }
        syn::Expr::Const(expr) => {
            init_scopes_for_block(context, scope_path, &expr.block)?;
        }
        syn::Expr::Continue(_) => {}
        syn::Expr::Field(expr) => {
            init_scopes_for_expr(context, scope_path, &expr.base)?;
        }
        syn::Expr::ForLoop(expr) => {
            let loop_scope_path = context
                .scopes
                .add_scope(scope_path, ScopePathComponent::for_loop(expr))?;
            init_scopes_for_expr(context, &loop_scope_path, &expr.expr)?;
            for statement in &expr.body.stmts {
                init_scopes_for_statement(context, &loop_scope_path, statement)?;
            }
        }
        syn::Expr::Group(expr) => {
            init_scopes_for_expr(context, scope_path, &expr.expr)?;
        }
        syn::Expr::If(expr) => {
            let if_then_scope_path = context
                .scopes
                .add_scope(scope_path, ScopePathComponent::if_then(expr))?;
            init_scopes_for_expr(context, &if_then_scope_path, &expr.cond)?;
            for statement in &expr.then_branch.stmts {
                init_scopes_for_statement(context, &if_then_scope_path, statement)?;
            }
            if let Some((_, else_branch)) = &expr.else_branch {
                init_scopes_for_expr(context, scope_path, else_branch)?;
            }
        }
        syn::Expr::Index(expr) => {
            init_scopes_for_expr(context, scope_path, &expr.expr)?;
            init_scopes_for_expr(context, scope_path, &expr.index)?;
        }
        syn::Expr::Infer(_) => {}
        syn::Expr::Let(expr) => {
            init_scopes_for_expr(context, scope_path, &expr.expr)?;
        }
        syn::Expr::Lit(_) => {}
        syn::Expr::Loop(expr) => init_scopes_for_block(context, scope_path, &expr.body)?,
        syn::Expr::Macro(_) => {}
        syn::Expr::Match(expr) => {
            init_scopes_for_expr(context, scope_path, &expr.expr)?;
            for arm in &expr.arms {
                let arm_scope_path = context.scopes.add_scope(
                    scope_path,
                    ScopePathComponent::match_arm(&Arc::new(arm.clone()).into()),
                )?;
                init_scopes_for_expr(context, &arm_scope_path, &arm.body)?;
            }
        }
        syn::Expr::MethodCall(expr) => {
            init_scopes_for_expr(context, scope_path, &expr.receiver)?;
            for arg in &expr.args {
                init_scopes_for_expr(context, scope_path, arg)?;
            }
        }
        syn::Expr::Paren(expr) => init_scopes_for_expr(context, scope_path, &expr.expr)?,
        syn::Expr::Path(_) => {}
        syn::Expr::Range(expr) => {
            if let Some(start) = &expr.start {
                init_scopes_for_expr(context, scope_path, start)?;
            }
            if let Some(end) = &expr.end {
                init_scopes_for_expr(context, scope_path, end)?;
            }
        }
        syn::Expr::RawAddr(expr) => init_scopes_for_expr(context, scope_path, &expr.expr)?,
        syn::Expr::Reference(expr) => init_scopes_for_expr(context, scope_path, &expr.expr)?,
        syn::Expr::Repeat(expr) => {
            init_scopes_for_expr(context, scope_path, &expr.expr)?;
            init_scopes_for_expr(context, scope_path, &expr.len)?;
        }
        syn::Expr::Return(expr) => {
            if let Some(expr) = &expr.expr {
                init_scopes_for_expr(context, scope_path, expr)?;
            }
        }
        syn::Expr::Struct(expr) => {
            for field in &expr.fields {
                init_scopes_for_expr(context, scope_path, &field.expr)?;
            }
            if let Some(rest) = &expr.rest {
                init_scopes_for_expr(context, scope_path, rest)?;
            }
        }
        syn::Expr::Try(expr) => init_scopes_for_expr(context, scope_path, &expr.expr)?,
        syn::Expr::TryBlock(expr) => init_scopes_for_block(context, scope_path, &expr.block)?,
        syn::Expr::Tuple(expr) => {
            for elem in &expr.elems {
                init_scopes_for_expr(context, scope_path, elem)?;
            }
        }
        syn::Expr::Unary(expr) => init_scopes_for_expr(context, scope_path, &expr.expr)?,
        syn::Expr::Unsafe(expr) => init_scopes_for_block(context, scope_path, &expr.block)?,
        syn::Expr::Verbatim(_) => {}
        syn::Expr::While(expr) => {
            let loop_scope_path = context
                .scopes
                .add_scope(scope_path, ScopePathComponent::while_(expr))?;
            init_scopes_for_expr(context, &loop_scope_path, &expr.cond)?;
            for statement in &expr.body.stmts {
                init_scopes_for_statement(context, &loop_scope_path, statement)?;
            }
        }
        syn::Expr::Yield(expr) => {
            if let Some(expr) = &expr.expr {
                init_scopes_for_expr(context, scope_path, expr)?;
            }
        }
        other => warn!(?other, "unknown expr"),
    }
    Ok(())
}

fn init_scopes_for_block(
    context: &mut InterpreterContext,
    scope_path: &ScopePath,
    block: &syn::Block,
) -> Result<()> {
    let impl_scope_path = context
        .scopes
        .add_scope(scope_path, ScopePathComponent::block(block))?;
    for statement in &block.stmts {
        init_scopes_for_statement(context, &impl_scope_path, statement)?;
    }
    Ok(())
}

fn init_scopes_for_statement(
    context: &mut InterpreterContext,
    scope_path: &ScopePath,
    statement: &syn::Stmt,
) -> Result<()> {
    match statement {
        syn::Stmt::Local(local) => {
            if let Some(init) = &local.init {
                init_scopes_for_expr(context, scope_path, &init.expr)?;
                if let Some((_, diverge)) = &init.diverge {
                    init_scopes_for_expr(context, scope_path, diverge)?;
                }
            }
        }
        syn::Stmt::Item(item) => {
            init_scopes_for_item(context, scope_path, item)?;
        }
        syn::Stmt::Expr(expr, _semi) => {
            init_scopes_for_expr(context, scope_path, expr)?;
        }
        syn::Stmt::Macro(_) => {}
    }
    Ok(())
}

fn init_scopes_for_impl_item(
    context: &mut InterpreterContext,
    scope_path: &ScopePath,
    item: &syn::ImplItem,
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

            init_scopes_for_expr(context, scope_path, &item.expr)?;
        }
        syn::ImplItem::Fn(item) => {
            let fn_scope_path = context.scopes.add_scope(
                scope_path,
                ScopePathComponent::Function(item.sig.ident.clone()),
            )?;
            register_fn_params(context.scopes.scope_mut(&fn_scope_path)?, &item.sig)?;

            for statement in &item.block.stmts {
                init_scopes_for_statement(context, &fn_scope_path, statement)?;
            }
        }
        syn::ImplItem::Type(item) => {
            let type_scope_path = context
                .scopes
                .add_scope(scope_path, ScopePathComponent::Type(item.ident.clone()))?;
            let type_scope = context.scopes.scope_mut(&type_scope_path)?;
            register_params(type_scope, &item.generics)?;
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
fn register_fn_params(scope: &mut Scope, signature: &syn::Signature) -> Result<Vec<Parameter>> {
    let mut params = register_params(scope, &signature.generics)?;
    params.extend(impl_trait_params(&scope.path, signature));
    scope.params = params.clone();
    Ok(params)
}

fn register_params(scope: &mut Scope, generics: &syn::Generics) -> Result<Vec<Parameter>> {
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
            syn::GenericParam::Lifetime(_) => {
                // TODO: support lifetime params
            }
            syn::GenericParam::Type(param) => {
                let param = TypeParameter::new(
                    scope.path.clone(),
                    param.ident.clone(),
                    param.default.clone(),
                );
                output.push(param.into());
            }
            syn::GenericParam::Const(param) => {
                let param = ConstParameter::new(
                    scope.path.clone(),
                    param.ident.clone(),
                    param.ty.clone(),
                    param.default.clone(),
                );
                output.push(param.into());
            }
        }
    }
    scope.params = output.clone();
    Ok(output)
}
