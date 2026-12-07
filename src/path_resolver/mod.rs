mod entrypoints;
mod errors;
mod generics;
mod glob_imports;
mod impls;
mod keywords;
mod preludes;
mod types;

pub use self::{
    entrypoints::{
        ResolutionContext, ResolvedImportPath, ValueDefinition, resolve_path_as_import,
        resolve_path_as_module,
    },
    generics::{LifetimeParseMode, TraitBound, parse_param_values},
    types::PathContext,
};

use {
    crate::{
        bail,
        definitions::{ImplItemDefinition, WrittenGenerics},
        error::{Error, ErrorId, ErrorLevel, Result, VecErrorDetailExt, WithErrSpan},
        infer::has_regions,
        namespace::{NamespaceKind, TypeNamespaceItemKind, ValueNamespaceItemKind},
        path_resolver::{
            errors::{
                ensure_generics_set, ensure_visible, expected_x_got_y_error, unresolved_name_error,
            },
            generics::{
                apply_generic_arguments, enum_to_type, struct_to_type, type_alias_to_type,
                union_to_type,
            },
            glob_imports::lookup_segment_in_glob_imports_in_scope,
            impls::{lookup_trait_item, lookup_type_associated_item},
            keywords::resolve_keyword_segment,
            preludes::{
                lookup_segment_in_preludes, resolve_extern_prelude_segment,
                use_lang_prelude_fallback,
            },
            types::{
                LookupType, ResolutionPos, ResolvePathArgs, ResolveStage, ResolvedPath,
                SegmentContext,
            },
        },
        scope_path::ScopePath,
        type_::{Type, syn_type_to_type},
    },
    std::collections::HashSet,
    syn::spanned::Spanned,
};

/// Try to resolve path as type in normal mode; if that fails, retry in lang prelude fallback mode.
fn resolve_path_as_type_both_stages(args: &mut ResolvePathArgs<'_>) -> Result<Type> {
    let result = resolve_path_as_type_single_stage(args, ResolveStage::Normal);

    if result.is_err() && use_lang_prelude_fallback(args.path, NamespaceKind::Type) {
        return resolve_path_as_type_single_stage(args, ResolveStage::LangPreludeFallback);
    }

    result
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
            TypeNamespaceItemKind::Enum(item) => {
                ensure_generics_set(
                    args.path,
                    item.params(),
                    || item.description_for_error(),
                    args.error_level,
                )?;
                Ok(Type::Enum(
                    enum_to_type(
                        args.context
                            .require_definitions(args.path, args.error_level)?,
                        &item,
                        true,
                        args.knowns,
                        &mut args.parse,
                        error_level,
                    )
                    .with_err_span(args.path)?,
                ))
            }
            TypeNamespaceItemKind::Struct(item) => {
                ensure_generics_set(
                    args.path,
                    item.params(),
                    || item.description_for_error(),
                    args.error_level,
                )?;
                Ok(Type::Struct(
                    struct_to_type(
                        args.context
                            .require_definitions(args.path, args.error_level)?,
                        &item,
                        true,
                        args.knowns,
                        &mut args.parse,
                        error_level,
                    )
                    .with_err_span(args.path)?,
                ))
            }
            TypeNamespaceItemKind::Union(item) => {
                ensure_generics_set(
                    args.path,
                    item.params(),
                    || item.description_for_error(),
                    args.error_level,
                )?;
                Ok(Type::Union(
                    union_to_type(
                        args.context
                            .require_definitions(args.path, args.error_level)?,
                        &item,
                        true,
                        args.knowns,
                        &mut args.parse,
                        error_level,
                    )
                    .with_err_span(args.path)?,
                ))
            }
            TypeNamespaceItemKind::PrimitiveType(type_) => Ok(type_),
            TypeNamespaceItemKind::TypeAlias(item) => {
                ensure_generics_set(
                    args.path,
                    item.params(),
                    || item.description_for_error(),
                    args.error_level,
                )?;
                type_alias_to_type(
                    args.context
                        .require_definitions(args.path, args.error_level)?,
                    &item,
                    true,
                    args.knowns,
                    &mut args.parse,
                    error_level,
                )
                .or_err_span(&args.path.span())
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
            ImplItemDefinition::Type(item) => Ok(item.type_or_unresolved()),
        },
        ResolvedPath::Type(type_) => Ok(type_),
        ResolvedPath::ValueNamespaceItem(_)
        | ResolvedPath::MacroNamespaceItem(_)
        | ResolvedPath::Trait(_)
        | ResolvedPath::EnumVariant(_)
        | ResolvedPath::Function(_)
        | ResolvedPath::ConstParameter(_) => {
            bail!(
                error_level,
                "requested resolve path as type, got {resolved:?}"
            );
        }
    }
}

/// Try to resolve the current segment against the namespaces of `scope` (and
/// the builtin type prelude). Returns `Ok(Some(_))` on success, `Ok(None)` if
/// the name isn't here (caller may walk to a parent scope), or an error if
/// the name was found but didn't fit `ctx.lookup_query`.
fn lookup_segment_in_scope(
    ctx: &mut SegmentContext<'_>,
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
    ctx: &mut SegmentContext<'_>,
    pos: &ResolutionPos,
) -> Result<ResolvedPath> {
    let mut error_details = Vec::new();

    match ctx.segment_namespace {
        NamespaceKind::Type => {
            if let Some(current_scope_path) = pos.scope_path() {
                let scope = ctx.interpreter.item_graph().scope(current_scope_path)?;
                // Type parameters take precedence over items in scope.
                if ctx.is_first_segment
                    && ctx
                        .original_scope_path
                        .inherits_params_from(current_scope_path)
                    && let Some(param) = scope.find_type_param(&ctx.segment.ident)
                {
                    return Ok(ResolvedPath::Type(Type::Parameter(param.clone())));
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
                                    ctx.interpreter
                                        .require_definitions(ctx.path, ctx.error_level)?,
                                    ctx.knowns,
                                    ctx.error_level,
                                )
                                .or_err_span(&ctx.path.span())?
                                .variant(item.ident())?,
                        ));
                    }
                    return Ok(ResolvedPath::TypeNamespaceItem(item.kind.clone()));
                }
            }
        }
        NamespaceKind::Value => {
            if let Some(current_scope_path) = pos.scope_path() {
                let scope = ctx.interpreter.item_graph().scope(current_scope_path)?;
                // Const parameters take precedence over items in scope.
                if ctx.is_first_segment
                    && ctx
                        .original_scope_path
                        .inherits_params_from(current_scope_path)
                    && let Some(param) = scope.find_const_param(&ctx.segment.ident)
                {
                    return Ok(ResolvedPath::ConstParameter(param.clone()));
                }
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
                                    ctx.interpreter
                                        .require_definitions(ctx.path, ctx.error_level)?,
                                    ctx.knowns,
                                    ctx.error_level,
                                )
                                .or_err_span(&ctx.path.span())?
                                .variant(item.ident())?,
                        ));
                    }
                    return Ok(ResolvedPath::ValueNamespaceItem(item.kind.clone()));
                }
            }
        }
        NamespaceKind::Macro => {
            if let ResolutionPos::Scope(pos) = pos {
                let scope = ctx.interpreter.item_graph().scope(pos)?;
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

/// Search for a matching item in `pos` that is either explicitly declared in
/// the scope or explicitly imported into it.
fn lookup_explicit_segment_in_scope(
    ctx: &mut SegmentContext<'_>,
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

/// Resolve a regular identifier path segment by searching `pos` and any
/// enclosing scopes (for the first segment) or just `pos` itself (otherwise)
/// using specified lookup type.
fn resolve_regular_segment_with_lookup_type(
    pos: &ResolutionPos,
    ctx: &mut SegmentContext<'_>,
    lookup_type: LookupType,
) -> Result<ResolvedPath> {
    if ctx.is_first_segment
        && ctx.stage == ResolveStage::Normal
        && let ResolutionPos::Scope(scope_path) = pos
    {
        let mut error_details = Vec::new();

        // Iterate over scopes that can contain the item the first segment is referring to.
        let mut walker = ctx.interpreter.item_graph().walker(scope_path.clone());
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
fn resolve_regular_segment(
    pos: &ResolutionPos,
    ctx: &mut SegmentContext<'_>,
) -> Result<ResolvedPath> {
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
        d.id() == ErrorId::AmbiguousGlobImport
            || d.id() == ErrorId::MissingTraitImpl
            || d.id() == ErrorId::ConflictingTraitImpl
    }) {
        Err(Error::from_details(error_details))
    } else if let Some(error) = outer_item_param_error(ctx) {
        Err(error)
    } else {
        Err(unresolved_name_error(pos, ctx).with_details(&error_details))
    }
}

/// The error for a path that names a generic parameter of an item it is written inside.
///
/// Only reached once resolution has failed, so the parameter is not shadowed by anything
/// nameable here: in `fn f<T>() { struct T; fn g(x: T) {} }`, `T` resolves to the struct and
/// never gets this far.
fn outer_item_param_error(ctx: &mut SegmentContext<'_>) -> Option<Error> {
    if !ctx.is_first_segment {
        return None;
    }
    let item_graph = ctx.interpreter.item_graph();
    let mut walker = item_graph.walker(ctx.original_scope_path.clone());
    loop {
        if !ctx
            .original_scope_path
            .inherits_params_from(walker.current_path())
        {
            let scope = walker.current().ok()?;
            let declared = match ctx.segment_namespace {
                NamespaceKind::Type => scope
                    .find_type_param(&ctx.segment.ident)
                    .map(|param| param.ident().clone()),
                NamespaceKind::Value => scope
                    .find_const_param(&ctx.segment.ident)
                    .map(|param| param.ident().clone()),
                NamespaceKind::Macro => None,
            };
            if let Some(declared) = declared {
                return Some(
                    Error::new(
                        ErrorId::GenericParamFromOuterItem,
                        &ctx.segment.ident,
                        "can't use generic parameters from outer item",
                        "use of generic parameter from outer item",
                        ctx.error_level,
                    )
                    .with_detail(&declared, "outer item's generic parameter declared here"),
                );
            }
        }
        if !walker.go_to_parent() {
            return None;
        }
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
        knowns,
        parse,
        error_level,
        written,
    } = args;
    // `Definitions` is `Copy`; take it out of the `&mut` borrow of `args`.
    let context = *context;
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
            context.require_definitions(path, *error_level)?,
            original_scope_path,
            &qself.ty,
            *path_context,
            knowns,
            parse,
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
            let trait_ = ResolutionContext {
                definitions: context.require_definitions(path, *error_level)?,
                scope_path: original_scope_path,
                knowns,
                error_level: *error_level,
            }
            .resolve_path_as_trait(
                &trait_path,
                &qself_type,
                *path_context,
                parse.reborrow(),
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
        let previous_segment_is_self_type = qself.is_none()
            && segment_index == 1
            && path
                .segments
                .first()
                .is_some_and(|first| first.ident == "Self");
        let ctx = &mut SegmentContext {
            interpreter: context,
            error_level: *error_level,
            path_context: *path_context,
            knowns,
            parse: parse.reborrow(),
            path,
            original_scope_path,
            segment_namespace,
            segment,
            is_first_segment,
            is_last_segment,
            previous_segment_is_self_type,
            stage,
            qself: *qself,
            qself_type: qself_type.as_ref(),
            next_segment,
            written_arguments: None,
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
            resolved = apply_generic_arguments(ctx, resolved)?;
        }

        if ctx.is_last_segment {
            // What a function is named through is the `Self` it is used with.
            let self_type = match &pos {
                ResolutionPos::Type(type_) => Some(type_),
                ResolutionPos::Trait(_) => qself_type.as_ref(),
                ResolutionPos::Scope(_) => None,
            };
            *written = WrittenGenerics {
                self_type: self_type.filter(|type_| has_regions(type_)).cloned(),
                arguments: ctx.written_arguments.take(),
            };
            return Ok(resolved);
        } else {
            pos = resolved.pos(ctx).or_err_span(&ctx.segment.span())?;
        }
    }
    unreachable!()
}
