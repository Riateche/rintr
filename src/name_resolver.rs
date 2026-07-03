use {
    crate::{
        context::InterpreterContext,
        error::{Error, ErrorId, unsupported},
        namespace::{
            MacroNamespaceItem, NamespaceKind, TypeNamespaceItemKind, ValueNamespaceStage1ItemKind,
        },
        scope::{Scope, ScopeKind},
        scope_path::{EnumVariantPath, ScopePath},
        type_::{EnumType, StructType, Type},
        value::ValueBox,
    },
    anyhow::{Context, bail, ensure},
    itertools::Itertools,
    serde::{Deserialize, Serialize},
    std::collections::HashSet,
    syn::spanned::Spanned,
};

pub fn resolve_path_as_enum_variant(
    context: &InterpreterContext,
    from_scope_path: &ScopePath,
    path: &syn::Path,
) -> anyhow::Result<EnumVariantPath> {
    let resolved = resolve_path(context, from_scope_path, path, NamespaceKind::Type)?;
    match resolved {
        ResolvedPath::TypeNamespaceItem(resolved) => match resolved {
            TypeNamespaceItemKind::EnumVariant(item) => Ok(item.path),
            _ => Err(expected_x_got_y_error(
                ErrorId::ExpectedEnumVariant,
                "enum variant",
                &resolved.description_for_error(),
                path,
            )),
        },
        ResolvedPath::ValueNamespaceItem(_) | ResolvedPath::MacroNamespaceItem(_) => {
            bail!("requested resolve path for Type, got {resolved:?}");
        }
    }
}

fn self_type(
    context: &InterpreterContext,
    from_scope_path: &ScopePath,
) -> anyhow::Result<Option<Type>> {
    let mut walker = context.scopes.walker(from_scope_path.clone());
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

pub fn resolve_path_as_type(
    context: &InterpreterContext,
    from_scope_path: &ScopePath,
    path: &syn::Path,
) -> anyhow::Result<Type> {
    // TODO: support paths nested in Self
    if path.leading_colon.is_none()
        && path.segments.len() == 1
        && path
            .segments
            .first()
            .is_some_and(|segment| segment.arguments.is_none() && segment.ident == "Self")
    {
        return self_type(context, from_scope_path)?.ok_or_else(|| {
            Error::single(
                ErrorId::UnresolvedName,
                path,
                "cannot find type `Self` in this scope".into(),
                "`Self` is only available in impls, traits, and type definitions".into(),
            )
            .into()
        });
    }

    let result = resolve_path_as_type_inner(context, from_scope_path, path, ResolveStage::Normal);

    if result.is_err() && use_lang_prelude_fallback(path, NamespaceKind::Type) {
        return resolve_path_as_type_inner(
            context,
            from_scope_path,
            path,
            ResolveStage::LangPreludeFallback,
        );
    }

    result
}

fn use_lang_prelude_fallback(path: &syn::Path, namespace: NamespaceKind) -> bool {
    path.leading_colon.is_none()
        && (namespace == NamespaceKind::Type || path.segments.len() > 1)
        && path
            .segments
            .first()
            .is_some_and(|segment| parse_builtin_type(&segment.ident.to_string()).is_some())
}

fn resolve_path_as_type_inner(
    context: &InterpreterContext,
    from_scope_path: &ScopePath,
    path: &syn::Path,
    stage: ResolveStage,
) -> anyhow::Result<Type> {
    let resolved = resolve_path_inner(context, from_scope_path, path, NamespaceKind::Type, stage)?;
    match resolved {
        ResolvedPath::TypeNamespaceItem(resolved) => match resolved {
            TypeNamespaceItemKind::Enum(item) => {
                Ok(Type::Enum(EnumType::new(item.scope_path, Vec::new())))
            }
            TypeNamespaceItemKind::Struct(item) => Ok(Type::Struct(StructType::new(
                item.struct_scope_path,
                Vec::new(),
            ))),
            TypeNamespaceItemKind::Union(_scope_path) => Err(unsupported(path, "union").into()),
            TypeNamespaceItemKind::PrimitiveType(type_) => Ok(type_),
            TypeNamespaceItemKind::TypeAlias(_) => Err(unsupported(path, "type alias").into()),
            TypeNamespaceItemKind::TypeParameter(param) => Ok(Type::GenericParameter(param)),
            TypeNamespaceItemKind::ExternCrate(_)
            | TypeNamespaceItemKind::Module(_)
            | TypeNamespaceItemKind::Trait(_)
            | TypeNamespaceItemKind::TraitAlias(_)
            | TypeNamespaceItemKind::EnumVariant { .. } => Err(expected_x_got_y_error(
                ErrorId::ExpectedType,
                "type",
                &resolved.description_for_error(),
                path,
            )),
        },
        ResolvedPath::ValueNamespaceItem(_) | ResolvedPath::MacroNamespaceItem(_) => {
            bail!("requested resolve path for Type, got {resolved:?}");
        }
    }
}

pub fn resolve_path_as_module(
    context: &InterpreterContext,
    from_scope_path: &ScopePath,
    path: &syn::Path,
) -> anyhow::Result<ScopePath> {
    let resolved = resolve_path(context, from_scope_path, path, NamespaceKind::Type)?;
    match resolved {
        ResolvedPath::TypeNamespaceItem(resolved) => match resolved {
            TypeNamespaceItemKind::Module(path) => Ok(path),
            _ => Err(expected_x_got_y_error(
                ErrorId::ExpectedModule,
                "module",
                &resolved.description_for_error(),
                path,
            )),
        },
        ResolvedPath::ValueNamespaceItem(_) | ResolvedPath::MacroNamespaceItem(_) => {
            bail!("requested resolve path for Type, got {resolved:?}");
        }
    }
}

pub enum StructVariantOrUnion {
    Struct(ScopePath),
    EnumVariant(EnumVariantPath),
    // Unions are not supported yet.
}

pub fn resolve_path_as_struct_variant_or_union(
    context: &InterpreterContext,
    from_scope_path: &ScopePath,
    path: &syn::Path,
) -> anyhow::Result<StructVariantOrUnion> {
    let resolved = resolve_path(context, from_scope_path, path, NamespaceKind::Type)?;
    match resolved {
        ResolvedPath::TypeNamespaceItem(resolved) => match resolved {
            TypeNamespaceItemKind::Struct(item) => {
                Ok(StructVariantOrUnion::Struct(item.struct_scope_path))
            }
            TypeNamespaceItemKind::EnumVariant(item) => {
                Ok(StructVariantOrUnion::EnumVariant(item.path))
            }
            _ => Err(expected_x_got_y_error(
                ErrorId::ExpectedStructVariantOrUnion,
                "struct, variant or union",
                &resolved.description_for_error(),
                path,
            )),
        },
        ResolvedPath::ValueNamespaceItem(_) | ResolvedPath::MacroNamespaceItem(_) => {
            bail!("requested resolve path for Type, got {resolved:?}");
        }
    }
}

pub fn resolve_path_as_trait(
    context: &InterpreterContext,
    from_scope_path: &ScopePath,
    path: &syn::Path,
) -> anyhow::Result<ScopePath> {
    let resolved = resolve_path(context, from_scope_path, path, NamespaceKind::Type)?;
    match resolved {
        ResolvedPath::TypeNamespaceItem(resolved) => match resolved {
            TypeNamespaceItemKind::Trait(item) => Ok(item.scope_path),
            _ => Err(expected_x_got_y_error(
                ErrorId::ExpectedTrait,
                "trait",
                &resolved.description_for_error(),
                path,
            )),
        },
        ResolvedPath::ValueNamespaceItem(_) | ResolvedPath::MacroNamespaceItem(_) => {
            bail!("requested resolve path for Type, got {resolved:?}");
        }
    }
}

pub fn resolve_path_as_value(
    context: &mut InterpreterContext,
    from_scope_path: &ScopePath,
    path: &syn::Path,
) -> anyhow::Result<ValueBox> {
    let resolved = resolve_path(context, from_scope_path, path, NamespaceKind::Value)?;
    match resolved {
        ResolvedPath::ValueNamespaceItem(resolved) => match resolved {
            ValueNamespaceStage1ItemKind::Function(item) => {
                Ok(item.definition(context)?.as_value())
            }
            ValueNamespaceStage1ItemKind::Struct(item) => {
                let value = item
                    .definition(context)?
                    .as_value()
                    .context("invalid value namespace item for struct")?;
                Ok(value)
            }
            ValueNamespaceStage1ItemKind::Variant(item) => item
                .definition(context)?
                .as_value()
                .context("invalid value namespace item for variant"),
            ValueNamespaceStage1ItemKind::Const(item) => {
                item.definition(context)?.evaluate(context)
            }
            ValueNamespaceStage1ItemKind::Static(_) => Err(unsupported(path, "static item").into()),
        },
        ResolvedPath::TypeNamespaceItem(_) | ResolvedPath::MacroNamespaceItem(_) => {
            bail!("requested resolve path for Value, got {resolved:?}");
        }
    }
}

fn expected_x_got_y_error(
    error_id: ErrorId,
    expected: &str,
    found: &str,
    path: &syn::Path,
) -> anyhow::Error {
    Error::single(
        error_id,
        path,
        format!("expected {expected}, found {found}"),
        format!("not a {expected}"),
    )
    .into()
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[allow(clippy::large_enum_variant)]
#[allow(
    clippy::enum_variant_names,
    reason = "just Type as variant name would be confusing because it's not just types"
)]
pub enum ResolvedPath {
    TypeNamespaceItem(TypeNamespaceItemKind),
    ValueNamespaceItem(ValueNamespaceStage1ItemKind),
    MacroNamespaceItem(MacroNamespaceItem),
}

impl ResolvedPath {
    pub fn description_for_error(&self) -> String {
        match self {
            ResolvedPath::TypeNamespaceItem(item) => item.description_for_error(),
            ResolvedPath::ValueNamespaceItem(item) => item.description_for_error(),
            ResolvedPath::MacroNamespaceItem(item) => item.description_for_error(),
        }
    }
}

fn ensure_no_leading_colon(
    path: &syn::Path,
    first_segment: &syn::PathSegment,
) -> anyhow::Result<()> {
    if let Some(leading_colon) = &path.leading_colon {
        let span = leading_colon
            .span()
            .join(first_segment.ident.span())
            .unwrap_or_else(|| first_segment.ident.span().clone());
        return Err(Error::single(
            ErrorId::KeywordInGlobalPath,
            &span,
            format!("global paths cannot start with `{}`", first_segment.ident),
            "invalid path".into(),
        )
        .into());
    }
    Ok(())
}

fn ensure_keyword_is_first_segment(
    is_first_segment: bool,
    segment: &syn::PathSegment,
) -> anyhow::Result<()> {
    if !is_first_segment {
        return Err(Error::single(
            ErrorId::KeywordNotAtStartOfPath,
            &segment.ident,
            format!(
                "`{}` in paths can only be used in start position",
                segment.ident
            ),
            "invalid path".into(),
        )
        .into());
    }
    Ok(())
}

fn unresolved_name_error(scope_path: &ScopePath, ctx: SegmentContext<'_>) -> anyhow::Error {
    Error::single(
        ErrorId::UnresolvedNameInPath,
        &ctx.segment.ident,
        if ctx.is_first_segment {
            format!("cannot find `{}` in current scope", ctx.segment.ident)
        } else {
            format!("cannot find `{}` in `{}`", ctx.segment.ident, scope_path)
        },
        "not found".into(),
    )
    .into()
}

/// Per-segment context.
#[derive(Clone, Copy)]
struct SegmentContext<'a> {
    interpreter: &'a InterpreterContext,
    /// The whole path being resolved (used for error reporting).
    path: &'a syn::Path,
    /// What kind of item the caller is looking up.
    namespace: NamespaceKind,
    /// The current segment.
    segment: &'a syn::PathSegment,
    is_first_segment: bool,
    is_last_segment: bool,
    /// Scope that contains the original path (for visibility resolution).
    original_scope_path: &'a ScopePath,

    stage: ResolveStage,
}

fn parse_builtin_type(name: &str) -> Option<Type> {
    Some(match name {
        "bool" => Type::Bool,
        "char" => Type::Char,
        "i8" => Type::I8,
        "i16" => Type::I16,
        "i32" => Type::I32,
        "i64" => Type::I64,
        "i128" => Type::I128,
        "isize" => Type::ISize,
        "u8" => Type::U8,
        "u16" => Type::U16,
        "u32" => Type::U32,
        "u64" => Type::U64,
        "u128" => Type::U128,
        "usize" => Type::USize,
        "f32" => Type::F32,
        "f64" => Type::F64,
        "f128" => Type::UnstableF128,
        "f16" => Type::UnstableF16,
        "str" => Type::Str,
        _ => return None,
    })
}

#[derive(Debug, Clone, Copy)]
enum LookupType {
    Regular,
    GlobImports,
    Preludes,
}

/// Try to resolve the current segment against the namespaces of `scope` (and
/// the builtin type prelude). Returns `Ok(Some(_))` on success, `Ok(None)` if
/// the name isn't here (caller may walk to a parent scope), or an error if
/// the name was found but didn't fit `ctx.lookup_query`.
fn lookup_segment_in_scope(
    scope: &Scope,
    ctx: SegmentContext<'_>,
    lookup_type: LookupType,
    visited_scopes: &mut HashSet<ScopePath>,
) -> anyhow::Result<Option<ResolvedPath>> {
    let use_type_namespace = !ctx.is_last_segment || ctx.namespace == NamespaceKind::Type;
    match lookup_type {
        LookupType::Regular => {
            // Always use type namespace for all segments except the last one.
            if use_type_namespace {
                if let Some(item) = scope.type_namespace.get(&ctx.segment.ident) {
                    if item.visibility.is_visible_in(ctx.original_scope_path) {
                        return Ok(Some(ResolvedPath::TypeNamespaceItem(item.kind.clone())));
                    }
                }
            } else {
                match ctx.namespace {
                    NamespaceKind::Type => unreachable!("handled above"),
                    NamespaceKind::Value => {
                        if let Some(item) = scope.value_namespace.get(&ctx.segment.ident) {
                            if item.visibility.is_visible_in(ctx.original_scope_path) {
                                return Ok(Some(ResolvedPath::ValueNamespaceItem(
                                    item.kind.clone(),
                                )));
                            }
                        }
                    }
                    NamespaceKind::Macro => {
                        if let Some(item) = scope.macro_namespace.get(&ctx.segment.ident) {
                            if item.visibility.is_visible_in(ctx.original_scope_path) {
                                return Ok(Some(ResolvedPath::MacroNamespaceItem(item.clone())));
                            }
                        }
                    }
                }
            }
            Ok(None)
        }
        LookupType::GlobImports => {
            let mut candidates = Vec::new();
            for import in &scope.glob_imports {
                if visited_scopes.insert(import.base_scope.clone()) {
                    let base_scope = ctx.interpreter.scopes.get(&import.base_scope)?;
                    if let Some(output) = lookup_segment_in_scope(
                        base_scope,
                        ctx,
                        LookupType::Regular,
                        visited_scopes,
                    )? {
                        candidates.push((import, output));
                    } else if let Some(output) = lookup_segment_in_scope(
                        base_scope,
                        ctx,
                        LookupType::GlobImports,
                        visited_scopes,
                    )? {
                        candidates.push((import, output));
                    }
                }
            }
            if candidates.len() > 1 {
                if candidates.iter().map(|(_, resolved)| resolved).all_equal() {
                    return Ok(Some(candidates.pop().unwrap().1));
                } else {
                    let mut error = Error::single(
                        ErrorId::AmbiguousGlobImport,
                        &ctx.path,
                        "ambiguous glob import".into(),
                        "ambiguous because of multiple glob imports of a name in the same module"
                            .into(),
                    );
                    for (import, resolved) in candidates {
                        error = error.with_detail(
                            &import.span,
                            format!("import of {} here", resolved.description_for_error()),
                        );
                    }
                    Err(error.into())
                }
            } else if let Some((_, resolved)) = candidates.pop() {
                Ok(Some(resolved))
            } else {
                Ok(None)
            }
        }
        LookupType::Preludes => {
            if use_type_namespace {
                if ctx.stage == ResolveStage::Normal {
                    // Search in extern prelude.
                    let package_id = scope.path.package_id();
                    if let Some(dep_package_id) = ctx
                        .interpreter
                        .scopes
                        .extern_prelude(package_id)?
                        .get(&ctx.segment.ident)
                    {
                        return Ok(Some(ResolvedPath::TypeNamespaceItem(
                            TypeNamespaceItemKind::Module(ScopePath::new_package_root(
                                dep_package_id.clone(),
                            )),
                        )));
                    }

                    // TODO: depends on edition and dependencies
                    let core_prelude_path =
                        ScopePath::parse_std_module_path("core::prelude::rust_2024")?;

                    if let Ok(prelude_scope) = ctx.interpreter.scopes.get(&core_prelude_path) {
                        if visited_scopes.insert(core_prelude_path.clone()) {
                            if let Some(output) = lookup_segment_in_scope(
                                prelude_scope,
                                ctx,
                                LookupType::Regular,
                                visited_scopes,
                            )? {
                                return Ok(Some(output));
                            } else if let Some(output) = lookup_segment_in_scope(
                                prelude_scope,
                                ctx,
                                LookupType::GlobImports,
                                visited_scopes,
                            )? {
                                return Ok(Some(output));
                            }
                        }
                    }
                }

                // Search in language prelude.
                if let Some(builtin_type) = parse_builtin_type(&ctx.segment.ident.to_string()) {
                    let resolved = ResolvedPath::TypeNamespaceItem(
                        TypeNamespaceItemKind::PrimitiveType(builtin_type),
                    );
                    return Ok(Some(resolved));
                }
            }

            Ok(None)
        }
    }
}

/// Resolve a regular identifier path segment by searching `pos` and any
/// enclosing scopes (for the first segment) or just `pos` itself (otherwise).
fn resolve_regular_segment(
    context: &InterpreterContext,
    pos: &ScopePath,
    ctx: SegmentContext<'_>,
) -> anyhow::Result<ResolvedPath> {
    if ctx.is_first_segment && ctx.stage == ResolveStage::LangPreludeFallback {
        if let Some(output) =
            resolve_regular_segment_stage(context, pos, ctx, LookupType::Preludes)?
        {
            return Ok(output);
        }
        return Err(unresolved_name_error(pos, ctx));
    }

    if let Some(output) = resolve_regular_segment_stage(context, pos, ctx, LookupType::Regular)? {
        return Ok(output);
    }

    if let Some(output) = resolve_regular_segment_stage(context, pos, ctx, LookupType::GlobImports)?
    {
        return Ok(output);
    }

    if ctx.is_first_segment {
        if let Some(output) =
            resolve_regular_segment_stage(context, pos, ctx, LookupType::Preludes)?
        {
            return Ok(output);
        }
    }

    Err(unresolved_name_error(pos, ctx))
}

fn resolve_regular_segment_stage(
    context: &InterpreterContext,
    pos: &ScopePath,
    ctx: SegmentContext<'_>,
    lookup_type: LookupType,
) -> anyhow::Result<Option<ResolvedPath>> {
    if ctx.is_first_segment && ctx.stage == ResolveStage::Normal {
        let mut walker = context.scopes.walker(pos.clone());
        loop {
            let scope = walker.current()?;
            let mut visited_scopes = HashSet::new();
            if let Some(resolved) =
                lookup_segment_in_scope(scope, ctx, lookup_type, &mut visited_scopes)?
            {
                return Ok(Some(resolved));
            }
            // Items brought in scope outside of the current module are not
            // visible inside the module — stop once we've walked up to one.
            if walker.current_path().is_module() || !walker.go_to_parent() {
                return Ok(None);
            }
        }
    } else {
        let scope = context.scopes.get(pos)?;
        let mut visited_scopes = HashSet::new();
        if let Some(resolved) =
            lookup_segment_in_scope(scope, ctx, lookup_type, &mut visited_scopes)?
        {
            Ok(Some(resolved))
        } else {
            Ok(None)
        }
    }
}

fn resolve_super_segment(
    pos: ScopePath,
    super_allowed: bool,
    ctx: SegmentContext<'_>,
) -> anyhow::Result<ResolvedPath> {
    // `super` is only allowed at the start of a path or following `self` or
    // another `super`.
    if !super_allowed {
        return Err(Error::single(
            ErrorId::KeywordNotAtStartOfPath,
            &ctx.segment.ident,
            format!(
                "`{}` in paths can only be used in start position",
                ctx.segment.ident
            ),
            "invalid path".into(),
        )
        .into());
    }
    let current_module = if ctx.is_first_segment {
        // Initial scope can be (for example) inside an impl or a function,
        // but the first `super` refers to the parent of the current module.
        pos.current_module_or_root()
    } else {
        // Previous segments could only be `self` or `super`, so
        // `pos` cannot point at anything other than a module or root.
        ensure!(
            pos.is_module() || pos.is_package_root(),
            "unexpected pos while handling super: {pos:?}"
        );
        pos
    };
    let parent = current_module.parent().ok_or_else(|| {
        Error::single(
            ErrorId::TooManySuperInPath,
            &ctx.segment.ident,
            "too many leading `super` keywords".into(),
            "too many `super`".into(),
        )
    })?;
    // Previous module could be nested in another non-module scope, so we
    // need to descend to the module scope again.
    Ok(ResolvedPath::TypeNamespaceItem(
        TypeNamespaceItemKind::Module(parent.current_module_or_root()),
    ))
}

pub fn resolve_path(
    context: &InterpreterContext,
    original_scope_path: &ScopePath,
    path: &syn::Path,
    namespace: NamespaceKind,
) -> anyhow::Result<ResolvedPath> {
    let result = resolve_path_inner(
        context,
        original_scope_path,
        path,
        namespace,
        ResolveStage::Normal,
    );

    if result.is_err() && use_lang_prelude_fallback(path, namespace) {
        return resolve_path_inner(
            context,
            original_scope_path,
            path,
            namespace,
            ResolveStage::LangPreludeFallback,
        );
    }

    result
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum ResolveStage {
    Normal,
    LangPreludeFallback,
}

fn resolve_path_inner(
    context: &InterpreterContext,
    original_scope_path: &ScopePath,
    path: &syn::Path,
    namespace: NamespaceKind,
    stage: ResolveStage,
) -> anyhow::Result<ResolvedPath> {
    let mut pos = original_scope_path.clone();

    // Allowed path forms with `super`:
    // * `self::super::super::...`
    // * `super::super::...`
    // Following a regular path segment with `super` is not allowed.
    let mut super_allowed = true;

    let segment_count = path.segments.len();
    if path.segments.is_empty() {
        bail!("cannot resolve empty path");
    }
    for (segment_index, segment) in path.segments.iter().enumerate() {
        let ctx = SegmentContext {
            interpreter: context,
            path,
            original_scope_path,
            namespace,
            segment,
            is_first_segment: segment_index == 0,
            is_last_segment: segment_index + 1 == segment_count,
            stage,
        };

        if !segment.arguments.is_none() {
            return Err(unsupported(&segment.arguments, "path arguments").into());
        }

        let resolved = match segment.ident.to_string().as_str() {
            "crate" => {
                // `crate` is not allowed in the middle of path.
                ensure_keyword_is_first_segment(ctx.is_first_segment, segment)?;
                // `::crate` is not allowed.
                ensure_no_leading_colon(path, segment)?;
                // `super` is not allowed after `crate`.
                super_allowed = false;
                ResolvedPath::TypeNamespaceItem(TypeNamespaceItemKind::Module(
                    original_scope_path.package_root(),
                ))
            }
            "self" => {
                // `self` is not allowed in the middle of path.
                ensure_keyword_is_first_segment(ctx.is_first_segment, segment)?;
                // `::self` is not allowed.
                ensure_no_leading_colon(path, segment)?;
                // `super` is allowed after `self` (super_allowed stays at true).
                ResolvedPath::TypeNamespaceItem(TypeNamespaceItemKind::Module(
                    original_scope_path.current_module_or_root(),
                ))
            }
            "Self" => {
                // `Self` is not allowed in the middle of path.
                ensure_keyword_is_first_segment(ctx.is_first_segment, segment)?;
                // `::Self` is not allowed.
                ensure_no_leading_colon(path, segment)?;
                return Err(unsupported(segment, "path starting with Self").into());
            }
            "super" => {
                // `::super` is not allowed.
                ensure_no_leading_colon(path, segment)?;
                // `super` is allowed after another `super` (super_allowed stays at true).
                resolve_super_segment(pos.clone(), super_allowed, ctx)?
            }
            _ => {
                // Regular identifier segment.
                super_allowed = false;
                if ctx.is_first_segment && path.leading_colon.is_some() {
                    let package_id = original_scope_path.package_id();
                    if let Some(dep_package_id) = ctx
                        .interpreter
                        .scopes
                        .extern_prelude(package_id)?
                        .get(&ctx.segment.ident)
                    {
                        ResolvedPath::TypeNamespaceItem(TypeNamespaceItemKind::Module(
                            ScopePath::new_package_root(dep_package_id.clone()),
                        ))
                    } else {
                        return Err(Error::single(
                            ErrorId::UnresolvedName,
                            &ctx.segment,
                            format!(
                                "could not find `{}` in the list of imported crates",
                                ctx.segment.ident
                            ),
                            "not found".into(),
                        )
                        .into());
                    }
                } else {
                    resolve_regular_segment(context, &pos, ctx)?
                }
            }
        };

        if ctx.is_last_segment {
            return Ok(resolved);
        } else {
            pos = match resolved {
                ResolvedPath::TypeNamespaceItem(item) => match item {
                    TypeNamespaceItemKind::ExternCrate(package_id) => {
                        ScopePath::new_package_root(package_id)
                    }
                    TypeNamespaceItemKind::Module(scope_path) => scope_path,
                    TypeNamespaceItemKind::Enum(item) => item.scope_path,
                    TypeNamespaceItemKind::Struct(item) => item.struct_scope_path,
                    TypeNamespaceItemKind::Union(scope_path) => scope_path,
                    TypeNamespaceItemKind::Trait(item) => item.scope_path,
                    TypeNamespaceItemKind::TraitAlias(scope_path) => scope_path,
                    TypeNamespaceItemKind::TypeAlias(scope_path) => scope_path,
                    TypeNamespaceItemKind::TypeParameter(_) => {
                        return Err(unsupported(path, "descend into type parameter").into());
                    }
                    TypeNamespaceItemKind::PrimitiveType(type_) => {
                        if let Some(scope) = type_.type_scope() {
                            scope
                        } else {
                            bail!("cannot descend into primitive type `{}`", type_);
                        }
                    }
                    TypeNamespaceItemKind::EnumVariant(variant) => {
                        let next_segment = &path.segments[segment_index + 1];
                        return Err(Error::single(
                            ErrorId::UnresolvedNameInPath,
                            &next_segment.ident,
                            format!(
                                "cannot find `{}` in enum variant `{}`",
                                next_segment.ident, variant.path
                            ),
                            "cannot descend into enum variant".into(),
                        )
                        .into());
                    }
                },
                ResolvedPath::ValueNamespaceItem(_) | ResolvedPath::MacroNamespaceItem(_) => bail!(
                    "expected ResolvedPath::TypeNamespaceItem for all segments except the last one"
                ),
            };
        }
    }
    unreachable!()
}
