use {
    crate::{
        bail,
        error::{Error, ErrorDetail, ErrorId, Result, VecErrorDetailExt},
        import::ResolvedGlobImport,
        path_resolver::{
            errors::unresolved_name_error,
            lookup_segment_in_scope,
            types::{LookupType, ResolutionPos, ResolvedPath, SegmentContext},
        },
        scope::Scope,
        scope_path::ScopePath,
    },
    itertools::Itertools,
    std::collections::HashSet,
};

/// Collect import candidate or error information from a single lookup in a glob import.
///
/// Helper for `lookup_segment_in_glob_imports_in_scope`.
fn lookup_segment_in_glob_import<'a>(
    ctx: &mut SegmentContext<'_>,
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
pub fn lookup_segment_in_glob_imports_in_scope(
    ctx: &mut SegmentContext<'_>,
    pos: &ResolutionPos,
    visited_scopes: &mut HashSet<ScopePath>,
) -> Result<ResolvedPath> {
    let error_level = ctx.error_level;
    let mut error_details = Vec::new();

    let scope_pos = pos
        .scope()
        .ok_or_else(|| unresolved_name_error(pos, ctx).with_details(&error_details))?;

    let scope = ctx.interpreter.item_graph().scope(scope_pos)?;
    let mut candidates = Vec::new();
    for import in &scope.glob_imports {
        // Prevent infinite cycle caused by circular glob imports.
        if visited_scopes.insert(import.base_scope.clone()) {
            let base_scope = ctx.interpreter.item_graph().scope(&import.base_scope)?;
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
