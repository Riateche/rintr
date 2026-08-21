mod entrypoints;
mod errors;
mod generics;
mod types;

pub use self::{
    entrypoints::{
        ResolvedImportPath, ValueDefinition, resolve_path_as_import, resolve_path_as_module,
        resolve_path_as_struct_variant_or_union, resolve_path_as_trait, resolve_path_as_type,
        resolve_path_as_value_definition,
    },
    types::PathContext,
};

use {
    crate::{
        bail,
        context::InterpreterContext,
        definitions::ImplItemDefinition,
        ensure,
        error::{
            Context, Error, ErrorDetail, ErrorId, ErrorLevel, Result, VecErrorDetailExt,
            unsupported,
        },
        import::ResolvedGlobImport,
        namespace::{NamespaceKind, TypeNamespaceItemKind, ValueNamespaceItemKind},
        path_resolver::{
            errors::{
                ensure_keyword_is_first_segment, ensure_no_leading_colon, ensure_visible,
                expected_x_got_y_error, unresolved_name_error,
            },
            generics::{apply_generic_arguments, enum_to_type, struct_to_type},
            types::{
                LookupType, ResolutionPos, ResolvePathArgs, ResolveStage, ResolvedPath,
                SegmentContext,
            },
        },
        scope::{Scope, ScopeKind},
        scope_path::ScopePath,
        scopes::AssociatedItemQuery,
        type_::{Type, UnresolvedAssociatedType},
        type_inference::syn_type_to_type,
    },
    itertools::Itertools,
    std::collections::HashSet,
    syn::spanned::Spanned,
};

/// Fetches the type of `Self` in the specified scope.
///
/// Inside enum and struct declarations, `Self` is equal to the type of the enum/struct.
/// Inside trait declarations, `Self` is the trait's implicit type parameter.
/// Inside `impl` blocks, `Self` is the type that owns the implementation.
/// In other places, `Self` is not available.
fn self_type(
    context: &InterpreterContext,
    original_scope_path: &ScopePath,
) -> Result<Option<Type>> {
    let mut walker = context.scopes.walker(original_scope_path.clone());
    loop {
        let scope = walker.current()?;
        if let Some(self_type) = &scope.self_type {
            return Ok(Some(self_type.clone()));
        }
        match scope.kind {
            ScopeKind::PackageRoot
            | ScopeKind::Module
            | ScopeKind::Impl
            | ScopeKind::Trait
            | ScopeKind::Type => {
                return Ok(None);
            }
            ScopeKind::Function
            | ScopeKind::Closure
            | ScopeKind::Block
            | ScopeKind::MatchArm
            | ScopeKind::ForLoop
            | ScopeKind::IfThen
            | ScopeKind::WhileLoop => {}
        }
        if !walker.go_to_parent() {
            return Ok(None);
        }
    }
}

/// Try to resolve path as type in normal mode; if that fails, retry in lang prelude fallback mode.
fn resolve_path_as_type_both_stages(args: &mut ResolvePathArgs<'_>) -> Result<Type> {
    let result = resolve_path_as_type_single_stage(args, ResolveStage::Normal);

    if result.is_err() && use_lang_prelude_fallback(args.path, NamespaceKind::Type) {
        return resolve_path_as_type_single_stage(args, ResolveStage::LangPreludeFallback);
    }

    result
}

/// Determines if the path could be resolved from lang prelude. Returns false
/// if we definitely can't resolve it from lang prelude (path cannot refer to a supported
/// item from the lang prelude). Returns true if resolution from lang prelude may be
/// possible.
///
/// This check allows us to skip lang prelude fallback stage if it's not necessary.
/// It also may lead to better error reporting because if it returns false, the
/// error from the normal stage is returned to the caller.
fn use_lang_prelude_fallback(path: &syn::Path, namespace: NamespaceKind) -> bool {
    // path starting with `::` cannot refer to lang prelude (e.g. `::u32` doesn't work).
    path.leading_colon.is_none()
        // Allow known built-in types (e.g. `u32`) and paths reaching into them (e.g. `u32::MAX`).
        && (namespace == NamespaceKind::Type || path.segments.len() > 1)
        && path
            .segments
            .first()
            .is_some_and(|segment| parse_builtin_type(&segment.ident.to_string()).is_some())
}

/// Execute a single stage of path resolution as type.
fn resolve_path_as_type_single_stage(
    args: &mut ResolvePathArgs<'_>,
    stage: ResolveStage,
) -> Result<Type> {
    let error_level = args.error_level;
    let resolved = resolve_path_single_stage(args, stage)?;
    match resolved {
        ResolvedPath::TypeNamespaceItem(resolved) => match resolved {
            // In type context, when no type parameters are specified in the path,
            // optional type parameters are considered set to default. For example,
            // if there is a `struct S<T = u32>`, type `S` in type context
            // must be interpreted as `S<u32>`.
            TypeNamespaceItemKind::Enum(item) => Ok(Type::Enum(enum_to_type(
                args.context,
                &item,
                true,
                error_level,
            )?)),
            TypeNamespaceItemKind::Struct(item) => Ok(Type::Struct(struct_to_type(
                args.context,
                &item,
                true,
                error_level,
            )?)),
            TypeNamespaceItemKind::Union(_scope_path) => {
                Err(unsupported(args.path, "union", error_level))
            }
            TypeNamespaceItemKind::PrimitiveType(type_) => Ok(type_),
            TypeNamespaceItemKind::TypeAlias(_) => {
                Err(unsupported(args.path, "type alias", error_level))
            }
            TypeNamespaceItemKind::ExternCrate(_)
            | TypeNamespaceItemKind::Module(_)
            | TypeNamespaceItemKind::Trait(_)
            | TypeNamespaceItemKind::TraitAlias(_)
            | TypeNamespaceItemKind::EnumVariant(_) => Err(expected_x_got_y_error(
                ErrorId::ExpectedType,
                "type",
                &resolved.description_for_error(),
                args.path,
                error_level,
            )),
        },
        ResolvedPath::ImplItem(item) => match item {
            item @ (ImplItemDefinition::Method(_) | ImplItemDefinition::Const(_)) => {
                bail!(error_level, "requested resolve path as type, got {item:?}")
            }
            ImplItemDefinition::Type(item) => {
                if let Some(type_) = item.type_() {
                    Ok(type_.clone())
                } else {
                    Ok(Type::AssociatedType(Box::new(
                        UnresolvedAssociatedType::new(
                            item.self_type().clone(),
                            item.trait_().clone(),
                            item.ident().clone(),
                        ),
                    )))
                }
            }
        },
        ResolvedPath::Type(type_) => Ok(type_),
        ResolvedPath::ValueNamespaceItem(_)
        | ResolvedPath::MacroNamespaceItem(_)
        | ResolvedPath::Trait(_)
        | ResolvedPath::EnumVariant(_)
        | ResolvedPath::Function(_) => {
            bail!(
                error_level,
                "requested resolve path as type, got {resolved:?}"
            );
        }
    }
}

fn parse_builtin_type(name: &str) -> Option<Type> {
    Some(match name {
        "bool" => Type::BOOL,
        "char" => Type::CHAR,
        "i8" => Type::I8,
        "i16" => Type::I16,
        "i32" => Type::I32,
        "i64" => Type::I64,
        "i128" => Type::I128,
        "isize" => Type::ISIZE,
        "u8" => Type::U8,
        "u16" => Type::U16,
        "u32" => Type::U32,
        "u64" => Type::U64,
        "u128" => Type::U128,
        "usize" => Type::USIZE,
        "f32" => Type::F32,
        "f64" => Type::F64,
        "f128" => Type::F128,
        "f16" => Type::F16,
        "str" => Type::Str,
        _ => return None,
    })
}

/// Try to resolve the current segment against the namespaces of `scope` (and
/// the builtin type prelude). Returns `Ok(Some(_))` on success, `Ok(None)` if
/// the name isn't here (caller may walk to a parent scope), or an error if
/// the name was found but didn't fit `ctx.lookup_query`.
fn lookup_segment_in_scope(
    ctx: SegmentContext<'_>,
    pos: &ResolutionPos,
    lookup_type: LookupType,
    visited_scopes: &mut HashSet<ScopePath>,
) -> Result<ResolvedPath> {
    match lookup_type {
        LookupType::Explicit => lookup_explicit_segment_in_scope(ctx, pos),
        LookupType::GlobImports => {
            lookup_segment_in_glob_imports_in_scope(ctx, pos, visited_scopes)
        }
        LookupType::Preludes => lookup_segment_in_preludes(ctx, pos, visited_scopes),
    }
}

/// Search for a matching type parameter or namespace item in `pos`.
fn lookup_explicit_segment_in_type_params_and_namespace(
    ctx: SegmentContext<'_>,
    pos: &ResolutionPos,
) -> Result<ResolvedPath> {
    let mut error_details = Vec::new();

    match ctx.segment_namespace {
        NamespaceKind::Type => {
            if let Some(current_scope_path) = pos.scope_path() {
                let scope = ctx.interpreter.scopes.get(current_scope_path)?;
                // Type parameters take precedence over items in scope.
                if ctx.is_first_segment
                    && let Some(param) = scope.find_generic_param(&ctx.segment.ident)
                {
                    return Ok(ResolvedPath::Type(Type::GenericParameter(param.clone())));
                } else if let Some((item_ident, item)) =
                    scope.type_namespace.get_key_value(&ctx.segment.ident)
                    && ensure_visible(
                        ctx,
                        &mut error_details,
                        &item.visibility,
                        item_ident,
                        || item.kind.description_for_error(),
                    )
                {
                    if let (
                        ResolutionPos::Type(Type::Enum(type_)),
                        TypeNamespaceItemKind::EnumVariant(item),
                    ) = (pos, &item.kind)
                    {
                        // Type parameters were probably set on `type_`, so
                        // we return `EnumVariantDefinition` to preserve them.
                        return Ok(ResolvedPath::EnumVariant(
                            type_
                                .enum_definition(
                                    ctx.interpreter,
                                    &ctx.path.span(),
                                    ctx.error_level,
                                )?
                                .variant(item.ident())?,
                        ));
                    }
                    return Ok(ResolvedPath::TypeNamespaceItem(item.kind.clone()));
                }
            }
        }
        NamespaceKind::Value => {
            if let Some(current_scope_path) = pos.scope_path() {
                let scope = ctx.interpreter.scopes.get(current_scope_path)?;
                if let Some((item_ident, item)) =
                    scope.value_namespace.get_key_value(&ctx.segment.ident)
                    && ensure_visible(
                        ctx,
                        &mut error_details,
                        &item.visibility,
                        item_ident,
                        || item.kind.description_for_error(),
                    )
                {
                    if let (
                        ResolutionPos::Type(Type::Enum(type_)),
                        ValueNamespaceItemKind::Variant(item),
                    ) = (pos, &item.kind)
                    {
                        // Type parameters were probably set on `type_`, so
                        // we return `EnumVariantDefinition` to preserve them.
                        return Ok(ResolvedPath::EnumVariant(
                            type_
                                .enum_definition(
                                    ctx.interpreter,
                                    &ctx.path.span(),
                                    ctx.error_level,
                                )?
                                .variant(item.ident())?,
                        ));
                    }
                    return Ok(ResolvedPath::ValueNamespaceItem(item.kind.clone()));
                }
            }
        }
        NamespaceKind::Macro => {
            if let ResolutionPos::Scope(pos) = pos {
                let scope = ctx.interpreter.scopes.get(pos)?;
                if let Some((item_ident, item)) =
                    scope.macro_namespace.get_key_value(&ctx.segment.ident)
                    && ensure_visible(
                        ctx,
                        &mut error_details,
                        &item.visibility,
                        item_ident,
                        || item.description_for_error(),
                    )
                {
                    return Ok(ResolvedPath::MacroNamespaceItem(item.clone()));
                }
            }
        }
    }

    bail!(unresolved_name_error(pos, ctx).with_details(&error_details));
}

// Looks for items on the current type.
fn lookup_type_associated_item(
    ctx: SegmentContext<'_>,
    pos: &ResolutionPos,
) -> Result<ResolvedPath> {
    let error_level = ctx.error_level;
    let mut error_details = Vec::new();

    if !ctx.is_first_segment
        && ctx.path_context == PathContext::Regular
        && let Some(type_) = pos.type_(ctx)?
    {
        let query = AssociatedItemQuery {
            ctx: ctx.interpreter,
            self_type: &type_,
            ident: &ctx.segment.ident,
            only_methods_with_receiver: false,
            only_in_scope: true,
            from_scope_path: ctx.original_scope_path,
            binding_frames: None,
            error_level,
            namespace: Some(ctx.segment_namespace),
        };
        match ctx.interpreter.scopes.associated_item(query) {
            Ok(impl_item) => return Ok(ResolvedPath::ImplItem(impl_item)),
            Err(err) => {
                error_details.add_details_filtering_first(
                    ctx.error_level,
                    &err,
                    ErrorId::AssociatedItemNotFound,
                );
            }
        }
    }

    bail!(unresolved_name_error(pos, ctx).with_details(&error_details));
}

// Looks for items on the current type.
fn lookup_trait_item(ctx: SegmentContext<'_>, pos: &ResolutionPos) -> Result<ResolvedPath> {
    let error_level = ctx.error_level;
    let mut error_details = Vec::new();

    if !ctx.is_first_segment
        && ctx.path_context == PathContext::Regular
        && let Some(trait_instance) = pos.trait_(ctx)?
        && trait_instance
            .trait_()
            .items()
            .iter()
            .any(|item| item.ident == ctx.segment.ident)
    {
        if let Some(qself_type) = ctx.qself_type {
            // Fully qualified path with known self type, e.g. `<u32 as Add>::add`.
            tracing::trace!(
                "segment lookup in trait {} for type {}",
                trait_instance.trait_().ident(),
                qself_type
            );
            let impl_ = ctx
                .interpreter
                .scopes
                .trait_impl(
                    ctx.interpreter,
                    qself_type,
                    (&trait_instance).into(),
                    &ctx.segment.span(),
                    error_level,
                )
                .map_err(|err| {
                    Error::new(
                        ErrorId::MissingTraitImpl,
                        &ctx.qself_span(),
                        format!(
                            "{} is not implemented for {}",
                            trait_instance.description_for_error(),
                            qself_type.description_for_error(),
                        ),
                        "missing trait implementation",
                        error_level,
                    )
                    .with_details(err.details_filtering_first(ErrorId::MissingTraitImpl))
                })?;
            let item = impl_
                .item(&ctx.segment.ident)
                .context(ctx.error_level, "missing expected item")?;
            if item.namespace() == ctx.segment_namespace {
                return Ok(ResolvedPath::ImplItem(item.clone()));
            } else if error_level == ErrorLevel::Detailed {
                error_details.push(ErrorDetail::new(
                    ErrorId::UnresolvedName,
                    item.ident(),
                    format!(
                        "expected {}, provided {}",
                        ctx.segment_namespace.text_for_error(),
                        item.description_for_error()
                    ),
                    None,
                    error_level,
                ));
            }
        } else {
            bail!(unsupported(ctx.path, "path to trait item", error_level));
        }
    }

    bail!(unresolved_name_error(pos, ctx).with_details(&error_details));
}

/// Search for a matching item in `pos` that is either explicitly declared in
/// the scope or explicitly imported into it.
fn lookup_explicit_segment_in_scope(
    ctx: SegmentContext<'_>,
    pos: &ResolutionPos,
) -> Result<ResolvedPath> {
    let mut error_details = Vec::new();

    match lookup_explicit_segment_in_type_params_and_namespace(ctx, pos) {
        Ok(output) => return Ok(output),
        Err(err) => {
            error_details.add_details_filtering_first(
                ctx.error_level,
                &err,
                ErrorId::UnresolvedNameInPath,
            );
        }
    }

    match lookup_type_associated_item(ctx, pos) {
        Ok(output) => return Ok(output),
        Err(err) => {
            error_details.add_details_filtering_first(
                ctx.error_level,
                &err,
                ErrorId::UnresolvedNameInPath,
            );
        }
    }

    match lookup_trait_item(ctx, pos) {
        Ok(output) => return Ok(output),
        Err(err) => {
            error_details.add_details_filtering_first(
                ctx.error_level,
                &err,
                ErrorId::UnresolvedNameInPath,
            );
        }
    }

    bail!(unresolved_name_error(pos, ctx).with_details(&error_details));
}

/// Collect import candidate or error information from a single lookup in a glob import.
///
/// Helper for `lookup_segment_in_glob_imports_in_scope`.
fn lookup_segment_in_glob_import<'a>(
    ctx: SegmentContext<'_>,
    import: &'a ResolvedGlobImport,
    base_scope: &Scope,
    lookup_type: LookupType,
    visited_scopes: &mut HashSet<ScopePath>,
    candidates: &mut Vec<(&'a ResolvedGlobImport, ResolvedPath)>,
    error_details: &mut Vec<ErrorDetail>,
) -> bool {
    match lookup_segment_in_scope(
        ctx,
        &ResolutionPos::Scope(base_scope.path.clone()),
        lookup_type,
        visited_scopes,
    ) {
        Ok(output) => {
            candidates.push((import, output));
            true
        }
        Err(err) => {
            error_details.add_details_filtering_first(
                ctx.error_level,
                &err,
                ErrorId::UnresolvedNameInPath,
            );
            false
        }
    }
}

/// Search for an item provided by glob imports.
fn lookup_segment_in_glob_imports_in_scope(
    ctx: SegmentContext<'_>,
    pos: &ResolutionPos,
    visited_scopes: &mut HashSet<ScopePath>,
) -> Result<ResolvedPath> {
    let error_level = ctx.error_level;
    let mut error_details = Vec::new();

    let scope_pos = pos
        .scope()
        .ok_or_else(|| unresolved_name_error(pos, ctx).with_details(&error_details))?;

    let scope = ctx.interpreter.scopes.get(scope_pos)?;
    let mut candidates = Vec::new();
    for import in &scope.glob_imports {
        // Prevent infinite cycle caused by circular glob imports.
        if visited_scopes.insert(import.base_scope.clone()) {
            let base_scope = ctx.interpreter.scopes.get(&import.base_scope)?;
            let found = lookup_segment_in_glob_import(
                ctx,
                import,
                base_scope,
                LookupType::Explicit,
                visited_scopes,
                &mut candidates,
                &mut error_details,
            );
            // If there is no matching explicit item,
            // search for items imported into `base_scope` by yet another glob import.
            if !found {
                lookup_segment_in_glob_import(
                    ctx,
                    import,
                    base_scope,
                    LookupType::GlobImports,
                    visited_scopes,
                    &mut candidates,
                    &mut error_details,
                );
            }
        }
    }
    if candidates.len() > 1 {
        // It's permitted to resolve a single item even if it's available
        // through multiple glob imports.
        if candidates.iter().map(|(_, resolved)| resolved).all_equal() {
            return Ok(candidates.pop().unwrap().1);
        } else {
            let mut error = Error::new(
                ErrorId::AmbiguousGlobImport,
                &ctx.path,
                "ambiguous glob import",
                "ambiguous because of multiple glob imports of a name in the same module",
                error_level,
            );
            for (import, resolved) in candidates {
                error = error.with_detail(
                    &import.span,
                    format!("import of {} here", resolved.description_for_error()),
                );
            }
            Err(error.with_details(&error_details))
        }
    } else if let Some((_, resolved)) = candidates.pop() {
        Ok(resolved)
    } else {
        bail!(unresolved_name_error(pos, ctx).with_details(&error_details));
    }
}

fn lookup_segment_in_prelude_scope(
    ctx: SegmentContext<'_>,
    prelude_scope: &Scope,
    lookup_type: LookupType,
    visited_scopes: &mut HashSet<ScopePath>,
    error_details: &mut Vec<ErrorDetail>,
) -> Option<ResolvedPath> {
    match lookup_segment_in_scope(
        ctx,
        &ResolutionPos::Scope(prelude_scope.path.clone()),
        lookup_type,
        visited_scopes,
    ) {
        Ok(output) => Some(output),
        Err(err) => {
            error_details.add_details_filtering_first(
                ctx.error_level,
                &err,
                ErrorId::UnresolvedNameInPath,
            );
            None
        }
    }
}

/// Search for an item provided by preludes.
fn lookup_segment_in_preludes(
    ctx: SegmentContext<'_>,
    pos: &ResolutionPos,
    visited_scopes: &mut HashSet<ScopePath>,
) -> Result<ResolvedPath> {
    let mut error_details = Vec::new();

    let scope_pos = pos
        .scope()
        .ok_or_else(|| unresolved_name_error(pos, ctx).with_details(&error_details))?;

    let scope = ctx.interpreter.scopes.get(scope_pos)?;
    // In `LangPreludeFallback`, we skip both extern prelude and core/alloc/std preludes.
    if ctx.stage == ResolveStage::Normal {
        if ctx.segment_namespace == NamespaceKind::Type {
            // Search in extern prelude (for paths starting with crate name).
            let package_id = scope.path.package_id();
            if let Some(dep_package_id) = ctx
                .interpreter
                .scopes
                .extern_prelude(package_id)?
                .get(&ctx.segment.ident)
            {
                return Ok(ResolvedPath::TypeNamespaceItem(
                    TypeNamespaceItemKind::Module(ScopePath::new_package_root(
                        dep_package_id.clone(),
                    )),
                ));
            }
        }

        // TODO: depends on edition and dependencies
        let core_prelude_path = ScopePath::parse_std_module_path("core::prelude::rust_2024")?;

        if let Ok(prelude_scope) = ctx.interpreter.scopes.get(&core_prelude_path)
            && visited_scopes.insert(core_prelude_path.clone())
        {
            // Unlike user provided glob imports, we don't care about conflicts here,
            // so we can just return the first found item.
            if let Some(output) = lookup_segment_in_prelude_scope(
                ctx,
                prelude_scope,
                LookupType::Explicit,
                visited_scopes,
                &mut error_details,
            ) {
                return Ok(output);
            }
            if let Some(output) = lookup_segment_in_prelude_scope(
                ctx,
                prelude_scope,
                LookupType::GlobImports,
                visited_scopes,
                &mut error_details,
            ) {
                return Ok(output);
            }
        }
    }

    if ctx.segment_namespace == NamespaceKind::Type {
        // Search in language prelude.
        if let Some(builtin_type) = parse_builtin_type(&ctx.segment.ident.to_string()) {
            let resolved = ResolvedPath::Type(builtin_type);
            return Ok(resolved);
        }
    }

    bail!(unresolved_name_error(pos, ctx).with_details(&error_details));
}

/// Resolve a regular identifier path segment by searching `pos` and any
/// enclosing scopes (for the first segment) or just `pos` itself (otherwise)
/// using specified lookup type.
fn resolve_regular_segment_with_lookup_type(
    pos: &ResolutionPos,
    ctx: SegmentContext<'_>,
    lookup_type: LookupType,
) -> Result<ResolvedPath> {
    if ctx.is_first_segment
        && ctx.stage == ResolveStage::Normal
        && let ResolutionPos::Scope(scope_path) = pos
    {
        let mut error_details = Vec::new();

        // Iterate over scopes that can contain the item the first segment is referring to.
        let mut walker = ctx.interpreter.scopes.walker(scope_path.clone());
        loop {
            let mut visited_scopes = HashSet::new();
            match lookup_segment_in_scope(
                ctx,
                &ResolutionPos::Scope(walker.current_path().clone()),
                lookup_type,
                &mut visited_scopes,
            ) {
                Ok(resolved) => return Ok(resolved),
                Err(err) => {
                    error_details.add_details_filtering_first(
                        ctx.error_level,
                        &err,
                        ErrorId::UnresolvedNameInPath,
                    );
                }
            }
            // Items brought in scope outside of the current module are not
            // visible inside the module — stop once we've walked up to one.
            if walker.current_path().is_module() || !walker.go_to_parent() {
                break;
            }
        }
        bail!(unresolved_name_error(pos, ctx).with_details(&error_details));
    } else {
        let mut visited_scopes = HashSet::new();
        lookup_segment_in_scope(ctx, pos, lookup_type, &mut visited_scopes)
    }
}

/// Resolve a regular identifier path segment by searching `pos` and any
/// enclosing scopes (for the first segment) or just `pos` itself (otherwise).
fn resolve_regular_segment(pos: &ResolutionPos, ctx: SegmentContext<'_>) -> Result<ResolvedPath> {
    let mut error_details = Vec::new();

    if ctx.is_first_segment && ctx.stage == ResolveStage::LangPreludeFallback {
        // In `LangPreludeFallback`, we skip and `Explicit` and `GlobImports` lookups
        // and only perform `Preludes` lookup.
        match resolve_regular_segment_with_lookup_type(pos, ctx, LookupType::Preludes) {
            Ok(output) => return Ok(output),
            Err(err) => {
                error_details.add_details_filtering_first(
                    ctx.error_level,
                    &err,
                    ErrorId::UnresolvedNameInPath,
                );
            }
        }
        bail!(unresolved_name_error(pos, ctx).with_details(&error_details));
    }

    match resolve_regular_segment_with_lookup_type(pos, ctx, LookupType::Explicit) {
        Ok(output) => return Ok(output),
        Err(err) => {
            error_details.add_details_filtering_first(
                ctx.error_level,
                &err,
                ErrorId::UnresolvedNameInPath,
            );
        }
    }

    match resolve_regular_segment_with_lookup_type(pos, ctx, LookupType::GlobImports) {
        Ok(output) => return Ok(output),
        Err(err) => {
            error_details.add_details_filtering_first(
                ctx.error_level,
                &err,
                ErrorId::UnresolvedNameInPath,
            );
        }
    }

    if ctx.is_first_segment {
        match resolve_regular_segment_with_lookup_type(pos, ctx, LookupType::Preludes) {
            Ok(output) => return Ok(output),
            Err(err) => {
                error_details.add_details_filtering_first(
                    ctx.error_level,
                    &err,
                    ErrorId::UnresolvedNameInPath,
                );
            }
        }
    }

    if error_details.first().is_some_and(|d| {
        d.id() == ErrorId::AmbiguousGlobImport || d.id() == ErrorId::MissingTraitImpl
    }) {
        Err(Error::from_details(error_details))
    } else {
        Err(unresolved_name_error(pos, ctx).with_details(&error_details))
    }
}

fn resolve_super_segment(
    pos: ResolutionPos,
    super_allowed: bool,
    ctx: SegmentContext<'_>,
) -> Result<ResolvedPath> {
    // `super` is only allowed at the start of a path or following `self` or
    // another `super`.
    if !super_allowed {
        bail!(Error::new(
            ErrorId::KeywordNotAtStartOfPath,
            &ctx.segment.ident,
            format!(
                "`{}` in paths can only be used in start position",
                ctx.segment.ident
            ),
            "invalid path",
            ctx.error_level,
        ));
    }
    let ResolutionPos::Scope(pos) = pos else {
        bail!(ctx.error_level, "unexpected super in non-scope position");
    };
    let current_module = if ctx.is_first_segment {
        // Initial scope can be (for example) inside an impl or a function,
        // but the first `super` refers to the parent of the current module.
        pos.current_module_or_root()
    } else {
        // Previous segments could only be `self` or `super`, so
        // `pos` cannot point at anything other than a module or root.
        ensure!(
            pos.is_module() || pos.is_package_root(),
            ctx.error_level,
            "unexpected pos while handling super: {pos:?}"
        );
        pos
    };
    let parent = current_module.parent().ok_or_else(|| {
        Error::new(
            ErrorId::TooManySuperInPath,
            &ctx.segment.ident,
            "too many leading `super` keywords",
            "too many `super`",
            ctx.error_level,
        )
    })?;
    // Previous module could be nested in another non-module scope, so we
    // need to descend to the module scope again.
    Ok(ResolvedPath::TypeNamespaceItem(
        TypeNamespaceItemKind::Module(parent.current_module_or_root()),
    ))
}

fn resolve_self_type_segment(ctx: SegmentContext<'_>) -> Result<ResolvedPath> {
    let self_type = self_type(ctx.interpreter, ctx.original_scope_path)?.ok_or_else(|| {
        Error::new(
            ErrorId::UnresolvedName,
            &ctx.segment,
            "cannot find type `Self` in this scope",
            "`Self` is only available in impls, traits, and type definitions",
            ctx.error_level,
        )
    })?;

    match ctx.segment_namespace {
        NamespaceKind::Type => Ok(ResolvedPath::Type(self_type)),
        NamespaceKind::Value => match &self_type {
            Type::Struct(struct_) => {
                let definition = struct_.struct_definition(
                    ctx.interpreter,
                    &ctx.path.span(),
                    ctx.error_level,
                )?;
                if !definition.is_value() {
                    bail!(expected_x_got_y_error(
                        ErrorId::ExpectedValue,
                        "value",
                        &struct_.description_for_error(),
                        ctx.path,
                        ctx.error_level
                    ));
                }
                Ok(ResolvedPath::Type(Type::Struct(struct_.clone())))
            }
            _ => {
                bail!(expected_x_got_y_error(
                    ErrorId::ExpectedValue,
                    "value",
                    &self_type.description_for_error(),
                    ctx.path,
                    ctx.error_level
                ));
            }
        },
        NamespaceKind::Macro => bail!(unsupported(&ctx.segment, "macro", ctx.error_level)),
    }
}

/// Common underlying implementation of path resolution for all entrypoint functions.
fn resolve_path(args: &mut ResolvePathArgs<'_>) -> Result<ResolvedPath> {
    let requested_error_level = args.error_level;
    args.error_level = ErrorLevel::Minimal;
    match resolve_path_both_stages(args) {
        Ok(value) => Ok(value),
        Err(err) => {
            if requested_error_level == ErrorLevel::Minimal {
                // Nobody will look at this error, so skip the whole diagnostics pass.
                return Err(err);
            }
            args.error_level = requested_error_level;
            match resolve_path_both_stages(args) {
                Ok(output) => bail!(
                    ErrorLevel::Detailed,
                    "unexpected success on diagnostics run\n\
                    previously errored with: {err}\n\
                    new output: {output:?}"
                ),
                Err(err) => Err(err),
            }
        }
    }
}

/// Try to resolve path in normal mode; if that fails, retry in lang prelude fallback mode.
fn resolve_path_both_stages(args: &mut ResolvePathArgs<'_>) -> Result<ResolvedPath> {
    let result = resolve_path_single_stage(args, ResolveStage::Normal);

    if result.is_err()
        && args.qself.is_none()
        && use_lang_prelude_fallback(args.path, args.namespace)
    {
        return resolve_path_single_stage(args, ResolveStage::LangPreludeFallback);
    }

    result
}

fn resolve_keyword_segment(
    ctx: SegmentContext<'_>,
    super_allowed: &mut bool,
    pos: &ResolutionPos,
) -> Result<Option<ResolvedPath>> {
    let segment = ctx.segment;
    let error_level = ctx.error_level;

    let path = match segment.ident.to_string().as_str() {
        "crate" => {
            // `crate` is not allowed in the middle of path.
            ensure_keyword_is_first_segment(ctx.is_first_segment, segment, error_level)?;
            // `::crate` is not allowed.
            ensure_no_leading_colon(ctx.path, segment, error_level)?;
            // `super` is not allowed after `crate`.
            *super_allowed = false;
            ResolvedPath::TypeNamespaceItem(TypeNamespaceItemKind::Module(
                ctx.original_scope_path.package_root(),
            ))
        }
        "self" => {
            // `self` is not allowed in the middle of path.
            ensure_keyword_is_first_segment(ctx.is_first_segment, segment, error_level)?;
            // `::self` is not allowed.
            ensure_no_leading_colon(ctx.path, segment, error_level)?;
            // `super` is allowed after `self` (super_allowed stays at true).
            if ctx.segment_namespace == NamespaceKind::Type {
                ResolvedPath::TypeNamespaceItem(TypeNamespaceItemKind::Module(
                    ctx.original_scope_path.current_module_or_root(),
                ))
            } else {
                bail!(expected_x_got_y_error(
                    ErrorId::ExpectedValue,
                    "value",
                    "module `self`",
                    ctx.path,
                    error_level
                ));
            }
        }
        "Self" => {
            // `Self` is not allowed in the middle of path.
            ensure_keyword_is_first_segment(ctx.is_first_segment, segment, error_level)?;
            // `::Self` is not allowed.
            ensure_no_leading_colon(ctx.path, segment, error_level)?;
            // `super` is not allowed after `Self`.
            *super_allowed = false;
            match ctx.path_context {
                PathContext::Regular => {}
                PathContext::Import => bail!(Error::new(
                    ErrorId::UnresolvedImport,
                    ctx.segment,
                    "`Self` cannot be used in imports",
                    "cannot use `Self` in imports",
                    error_level
                )),
                PathContext::VisibilitySpecifier => bail!(Error::new(
                    ErrorId::IncorrectVisibility,
                    ctx.segment,
                    "`Self` cannot be used in a visibility specifier",
                    "cannot use `Self` in a visibility specifier",
                    error_level
                )),
            }
            resolve_self_type_segment(ctx)?
        }
        "super" => {
            // `::super` is not allowed.
            ensure_no_leading_colon(ctx.path, segment, error_level)?;
            // `super` is allowed after another `super` (super_allowed stays at true).
            resolve_super_segment(pos.clone(), *super_allowed, ctx)?
        }
        _ => return Ok(None),
    };
    Ok(Some(path))
}

fn resolve_extern_prelude_segment(ctx: SegmentContext<'_>) -> Result<ResolvedPath> {
    // Checked by caller.
    debug_assert!(ctx.is_first_segment && ctx.path.leading_colon.is_some());
    let package_id = ctx.original_scope_path.package_id();
    if let Some(dep_package_id) = ctx
        .interpreter
        .scopes
        .extern_prelude(package_id)?
        .get(&ctx.segment.ident)
    {
        Ok(ResolvedPath::TypeNamespaceItem(
            TypeNamespaceItemKind::Module(ScopePath::new_package_root(dep_package_id.clone())),
        ))
    } else {
        bail!(Error::new(
            ErrorId::UnresolvedName,
            &ctx.segment,
            format!(
                "could not find `{}` in the list of imported crates",
                ctx.segment.ident
            ),
            "not found",
            ctx.error_level,
        ));
    }
}

/// Perform the requested `stage` of path resolution.
fn resolve_path_single_stage(
    args: &mut ResolvePathArgs<'_>,
    stage: ResolveStage,
) -> Result<ResolvedPath> {
    let ResolvePathArgs {
        context,
        original_scope_path,
        qself,
        path,
        namespace,
        path_context,
        error_level,
    } = args;
    let mut pos = ResolutionPos::Scope(original_scope_path.clone());

    // Allowed path forms with `super`:
    // * `self::super::super::...`
    // * `super::super::...`
    // Following a regular path segment with `super` is not allowed.
    let mut super_allowed = true;

    let segment_count = path.segments.len();
    if path.segments.is_empty() {
        bail!(ErrorLevel::Detailed, "cannot resolve empty path");
    }

    let qself_type = if let Some(qself) = qself {
        super_allowed = false;
        let qself_type = syn_type_to_type(
            context,
            original_scope_path,
            &qself.ty,
            *path_context,
            *error_level,
        )?;
        if qself.position == 0 {
            // position = 0: `<Vec<T>>::AssociatedItem`
            pos = ResolutionPos::Type(qself_type.clone());
        } else {
            // e.g. position = 3: `<Vec<T> as a::b::Trait>::AssociatedItem`
            let trait_path = syn::Path {
                leading_colon: path.leading_colon.clone(),
                segments: path.segments.iter().take(qself.position).cloned().collect(),
            };
            let trait_ = resolve_path_as_trait(
                context,
                original_scope_path,
                &trait_path,
                &qself_type,
                *path_context,
                *error_level,
            )?;
            pos = ResolutionPos::Trait(trait_);
        }
        Some(qself_type)
    } else {
        None
    };
    // Skip segments that were already processed as qself trait path.
    let num_skip = qself.as_ref().map_or(0, |qself| qself.position);

    for (segment_index, segment) in path.segments.iter().enumerate().skip(num_skip) {
        let is_first_segment = segment_index == 0 && qself.is_none();
        let is_last_segment = segment_index + 1 == segment_count;
        // Always use type namespace for all segments except the last one.
        let segment_namespace = if !is_last_segment || *namespace == NamespaceKind::Type {
            NamespaceKind::Type
        } else {
            *namespace
        };
        let next_segment = path.segments.get(segment_index + 1);
        let ctx = SegmentContext {
            interpreter: context,
            error_level: *error_level,
            path_context: *path_context,
            path,
            original_scope_path,
            segment_namespace,
            segment,
            is_first_segment,
            is_last_segment,
            stage,
            qself: *qself,
            qself_type: qself_type.as_ref(),
            next_segment,
        };

        let mut resolved =
            if let Some(path) = resolve_keyword_segment(ctx, &mut super_allowed, &pos)? {
                path
            } else {
                // Regular identifier segment.
                super_allowed = false;
                if ctx.is_first_segment && path.leading_colon.is_some() {
                    resolve_extern_prelude_segment(ctx)?
                } else {
                    resolve_regular_segment(&pos, ctx)?
                }
            };

        if !ctx.segment.arguments.is_empty() {
            resolved = apply_generic_arguments(&ctx, resolved)?;
        }

        if ctx.is_last_segment {
            return Ok(resolved);
        } else {
            pos = resolved.pos(ctx)?;
        }
    }
    unreachable!()
}
