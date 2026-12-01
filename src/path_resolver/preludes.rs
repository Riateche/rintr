use {
    crate::{
        bail,
        error::{Error, ErrorDetail, ErrorId, Result, VecErrorDetailExt},
        macros::MACRO_ALLOC_CRATE,
        namespace::{NamespaceKind, TypeNamespaceItemKind},
        path_resolver::{
            errors::unresolved_name_error,
            lookup_segment_in_scope,
            types::{LookupType, ResolutionPos, ResolveStage, ResolvedPath, SegmentContext},
        },
        scope::Scope,
        scope_path::ScopePath,
        type_::Type,
    },
    std::collections::HashSet,
};

/// Determines if the path could be resolved from lang prelude. Returns false
/// if we definitely can't resolve it from lang prelude (path cannot refer to a supported
/// item from the lang prelude). Returns true if resolution from lang prelude may be
/// possible.
///
/// This check allows us to skip lang prelude fallback stage if it's not necessary.
/// It also may lead to better error reporting because if it returns false, the
/// error from the normal stage is returned to the caller.
pub fn use_lang_prelude_fallback(path: &syn::Path, namespace: NamespaceKind) -> bool {
    // path starting with `::` cannot refer to lang prelude (e.g. `::u32` doesn't work).
    path.leading_colon.is_none()
        // Allow known built-in types (e.g. `u32`) and paths reaching into them (e.g. `u32::MAX`).
        && (namespace == NamespaceKind::Type || path.segments.len() > 1)
        && path
            .segments
            .first()
            .is_some_and(|segment| parse_builtin_type(&segment.ident.to_string()).is_some())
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

fn lookup_segment_in_prelude_scope(
    ctx: &mut SegmentContext<'_>,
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
pub fn lookup_segment_in_preludes(
    ctx: &mut SegmentContext<'_>,
    pos: &ResolutionPos,
    visited_scopes: &mut HashSet<ScopePath>,
) -> Result<ResolvedPath> {
    let mut error_details = Vec::new();

    let scope_pos = pos
        .scope()
        .ok_or_else(|| unresolved_name_error(pos, ctx).with_details(&error_details))?;

    let scope = ctx.interpreter.item_graph().scope(scope_pos)?;
    // In `LangPreludeFallback`, we skip both extern prelude and core/alloc/std preludes.
    if ctx.stage == ResolveStage::Normal {
        if ctx.segment_namespace == NamespaceKind::Type {
            // Search in extern prelude (for paths starting with crate name).
            let package_id = scope.path.package_id();
            if let Some(dep_package_id) = ctx
                .interpreter
                .item_graph()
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

        if let Ok(prelude_scope) = ctx.interpreter.item_graph().scope(&core_prelude_path)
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

pub fn resolve_extern_prelude_segment(ctx: &mut SegmentContext<'_>) -> Result<ResolvedPath> {
    // Checked by caller.
    debug_assert!(ctx.is_first_segment && ctx.path.leading_colon.is_some());
    let package_id = ctx.original_scope_path.package_id();
    // A path written by one of our macro expansions, which names the crate the way `$crate`
    // does: whether or not the user's code has brought it into the extern prelude.
    if ctx.segment.ident == MACRO_ALLOC_CRATE
        && let Some(dependency) = ctx
            .interpreter
            .item_graph()
            .dependencies(package_id)?
            .get("alloc")
    {
        return Ok(ResolvedPath::TypeNamespaceItem(
            TypeNamespaceItemKind::Module(ScopePath::new_package_root(
                dependency.package_id.clone(),
            )),
        ));
    }
    if let Some(dep_package_id) = ctx
        .interpreter
        .item_graph()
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
