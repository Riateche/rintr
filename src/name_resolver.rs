use {
    crate::{
        context::InterpreterContext,
        error::{Error, ErrorId, unsupported},
        executor::{ExpressionOutput, execute_expression},
        namespace::{
            MacroNamespaceStage1Item, NamespaceKind, TypeNamespaceStage1ItemKind,
            ValueNamespaceItem, ValueNamespaceStage1ItemKind,
        },
        scope::Scope,
        scope_path::{ScopePath, ScopePathComponent},
        type_::Type,
        value::{FnValue, ValueBox},
    },
    anyhow::{Context, bail, ensure},
    itertools::Itertools,
    std::collections::HashSet,
    syn::{Ident, spanned::Spanned},
};

#[derive(Debug, Clone, PartialEq)]
pub struct EnumVariantPath {
    pub enum_scope: ScopePath,
    pub variant: Ident,
}

pub fn resolve_path_as_enum_variant(
    context: &InterpreterContext,
    from_scope_path: &ScopePath,
    path: &syn::Path,
) -> anyhow::Result<EnumVariantPath> {
    let resolved = resolve_path(context, from_scope_path, path, NamespaceKind::Type)?;
    match resolved {
        ResolvedPath::TypeNamespaceItem(resolved) => match resolved {
            TypeNamespaceStage1ItemKind::EnumVariant(item) => Ok(item.path),
            _ => Err(expected_x_got_y_error2(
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

pub fn resolve_path_as_type(
    context: &InterpreterContext,
    from_scope_path: &ScopePath,
    path: &syn::Path,
) -> anyhow::Result<Type> {
    let resolved = resolve_path(context, from_scope_path, path, NamespaceKind::Type)?;
    match resolved {
        ResolvedPath::TypeNamespaceItem(resolved) => match resolved {
            TypeNamespaceStage1ItemKind::Enum(item) => Ok(Type::Enum(item.scope_path)),
            TypeNamespaceStage1ItemKind::Struct(item) => Ok(Type::Struct(item.scope_path)),
            TypeNamespaceStage1ItemKind::Union(_scope_path) => {
                Err(unsupported(path, "union").into())
            }
            TypeNamespaceStage1ItemKind::PrimitiveType(type_) => Ok(type_),
            TypeNamespaceStage1ItemKind::TypeAlias(_) => {
                Err(unsupported(path, "type alias").into())
            }
            TypeNamespaceStage1ItemKind::ExternCrate(_)
            | TypeNamespaceStage1ItemKind::Module(_)
            | TypeNamespaceStage1ItemKind::Trait(_)
            | TypeNamespaceStage1ItemKind::TraitAlias(_)
            | TypeNamespaceStage1ItemKind::EnumVariant { .. } => Err(expected_x_got_y_error2(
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
            TypeNamespaceStage1ItemKind::Module(path) => Ok(path),
            _ => Err(expected_x_got_y_error2(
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
            TypeNamespaceStage1ItemKind::Struct(item) => {
                Ok(StructVariantOrUnion::Struct(item.scope_path))
            }
            TypeNamespaceStage1ItemKind::EnumVariant(item) => {
                Ok(StructVariantOrUnion::EnumVariant(item.path))
            }
            _ => Err(expected_x_got_y_error2(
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
            TypeNamespaceStage1ItemKind::Trait(item) => Ok(item.scope_path),
            _ => Err(expected_x_got_y_error2(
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
    let item = match resolved {
        ResolvedPath::ValueNamespaceItem(resolved) => {
            let (scope_path, ident) = match resolved {
                ValueNamespaceStage1ItemKind::Function(item) => {
                    let Some((parent_scope_path, ScopePathComponent::Function(ident))) =
                        item.scope_path().split_last()
                    else {
                        bail!("invalid function path: {path:?}");
                    };
                    (parent_scope_path, ident)
                }
                ValueNamespaceStage1ItemKind::Struct(item) => {
                    let Some((parent_scope_path, ScopePathComponent::Type(ident))) =
                        item.scope_path().split_last()
                    else {
                        bail!("invalid struct path: {path:?}");
                    };
                    (parent_scope_path, ident)
                }
                ValueNamespaceStage1ItemKind::Variant(variant) => (
                    variant.path().enum_scope.clone(),
                    variant.path().variant.clone(),
                ),
                ValueNamespaceStage1ItemKind::Const(item) => (
                    item.parent_scope_path().clone(),
                    item.item().ident().clone(),
                ),
                ValueNamespaceStage1ItemKind::Static(item) => {
                    (item.parent_scope_path().clone(), item.item().ident.clone())
                }
            };

            context
                .scopes
                .get(&scope_path)?
                .value_namespace
                .get(&ident)
                .context("missing value namespace item")?
                .clone()
        }
        ResolvedPath::TypeNamespaceItem(_) | ResolvedPath::MacroNamespaceItem(_) => {
            bail!("requested resolve path for Value, got {resolved:?}");
        }
    };

    match item {
        ValueNamespaceItem::Function(definition) => Ok(ValueBox::new(FnValue(definition))),
        ValueNamespaceItem::UnitStruct(definition) => Ok(ValueBox::new(
            definition
                .create_unit_value()
                .context("non-unit struct in ")?,
        )),
        ValueNamespaceItem::UnitVariant(definition) => Ok(ValueBox::new(
            definition
                .create_unit_value()
                .context("non-unit struct in ")?,
        )),
        ValueNamespaceItem::Const(definition) => {
            let value = execute_expression(
                context,
                definition.parent_scope(),
                definition.expr(),
                Some(definition.type_()),
            )?;
            match value {
                ExpressionOutput::Value(value) => Ok(value),
                ExpressionOutput::Break(request) => Err(request.break_outside_loop_error().into()),
                ExpressionOutput::Continue(request) => {
                    Err(request.continue_outside_loop_error().into())
                }
                ExpressionOutput::Return(request) => Err(request.return_outside_fn_error().into()),
            }
        }
    }
}

fn expected_x_got_y_error2(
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

#[derive(Debug, Clone, PartialEq)]
#[allow(clippy::large_enum_variant)]
#[allow(
    clippy::enum_variant_names,
    reason = "just Type as variant name would be confusing because it's not just types"
)]
pub enum ResolvedPath {
    TypeNamespaceItem(TypeNamespaceStage1ItemKind),
    ValueNamespaceItem(ValueNamespaceStage1ItemKind),
    MacroNamespaceItem(MacroNamespaceStage1Item),
}

impl ResolvedPath {
    fn matches(&self, namespace: NamespaceKind) -> bool {
        match self {
            Self::TypeNamespaceItem(_) => namespace == NamespaceKind::Type,
            Self::ValueNamespaceItem(_) => namespace == NamespaceKind::Value,
            Self::MacroNamespaceItem(_) => namespace == NamespaceKind::Macro,
        }
    }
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
            .unwrap_or(first_segment.ident.span());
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

fn expected_x_got_y_error(found: &str, ctx: SegmentContext<'_>) -> anyhow::Error {
    let error_id = match ctx.namespace {
        NamespaceKind::Type => ErrorId::ExpectedType,
        NamespaceKind::Value => ErrorId::ExpectedValue,
        NamespaceKind::Macro => ErrorId::Unsupported,
    };
    let expected_text = ctx.namespace.text_for_error();
    Error::single(
        error_id,
        ctx.path,
        format!("expected {expected_text}, found {found}"),
        format!("not a {expected_text}"),
    )
    .into()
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
    /// The segment following `segment`, if any.
    next_segment: Option<&'a syn::PathSegment>,
    is_first_segment: bool,
    is_last_segment: bool,
    /// Scope that contains the original path (for visibility resolution).
    original_scope_path: &'a ScopePath,
}

/// Produces `Output(output)` if `ctx.lookup_query` matches the resolved item;
/// otherwise an "expected X, found Y" error.
fn check_item_kind(output: ResolvedPath, ctx: SegmentContext<'_>) -> anyhow::Result<ResolvedPath> {
    if output.matches(ctx.namespace) {
        Ok(output)
    } else {
        Err(expected_x_got_y_error(&output.description_for_error(), ctx))
    }
}

fn module_path_or_descend(
    new_pos: ScopePath,
    ctx: SegmentContext<'_>,
) -> anyhow::Result<ResolvedPath> {
    let resolved = ResolvedPath::TypeNamespaceItem(TypeNamespaceStage1ItemKind::Module(new_pos));
    if ctx.is_last_segment {
        check_item_kind(resolved, ctx)
    } else {
        Ok(resolved)
    }
}

/// Handle a path segment that points at a type (enum, struct, trait):
/// either output the given `ResolvedPath` (if last segment), or descend into the
/// type's scope so that the rest of the path resolves inside it.
fn type_or_descend(
    output: TypeNamespaceStage1ItemKind,
    ctx: SegmentContext<'_>,
) -> anyhow::Result<ResolvedPath> {
    let resolved = ResolvedPath::TypeNamespaceItem(output);
    if ctx.is_last_segment {
        check_item_kind(resolved, ctx)
    } else {
        Ok(resolved)
    }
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
        "str" => Type::Str,
        _ => return None,
    })
}

fn resolve_builtin_type(type_: Type, ctx: SegmentContext<'_>) -> anyhow::Result<ResolvedPath> {
    let resolved =
        ResolvedPath::TypeNamespaceItem(TypeNamespaceStage1ItemKind::PrimitiveType(type_));
    if ctx.is_last_segment {
        check_item_kind(resolved, ctx)
    } else {
        Ok(resolved)
    }
}

fn resolve_type_ns_item(
    item: &TypeNamespaceStage1ItemKind,
    scope_path: &ScopePath,
    ctx: SegmentContext<'_>,
) -> anyhow::Result<ResolvedPath> {
    match item {
        TypeNamespaceStage1ItemKind::Module(scope_path) => {
            module_path_or_descend(scope_path.clone(), ctx)
        }
        TypeNamespaceStage1ItemKind::Enum(enum_definition) => type_or_descend(
            TypeNamespaceStage1ItemKind::Enum(enum_definition.clone()),
            ctx,
        ),
        TypeNamespaceStage1ItemKind::EnumVariant(variant) => {
            // Enum variants cannot have further segments after them.
            if let Some(next) = ctx.next_segment {
                return Err(Error::single(
                    ErrorId::UnresolvedNameInPath,
                    &ctx.segment.ident,
                    format!(
                        "cannot find `{}` in enum variant `{}`",
                        next.ident, scope_path
                    ),
                    "not found".into(),
                )
                .into());
            }
            Ok(ResolvedPath::TypeNamespaceItem(
                TypeNamespaceStage1ItemKind::EnumVariant(variant.clone()),
            ))
        }
        TypeNamespaceStage1ItemKind::Struct(item) => {
            type_or_descend(TypeNamespaceStage1ItemKind::Struct(item.clone()), ctx)
        }
        TypeNamespaceStage1ItemKind::Union(scope_path) => {
            type_or_descend(TypeNamespaceStage1ItemKind::Union(scope_path.clone()), ctx)
        }
        TypeNamespaceStage1ItemKind::PrimitiveType(type_) => type_or_descend(
            TypeNamespaceStage1ItemKind::PrimitiveType(type_.clone()),
            ctx,
        ),
        TypeNamespaceStage1ItemKind::Trait(item) => {
            type_or_descend(TypeNamespaceStage1ItemKind::Trait(item.clone()), ctx)
        }
        TypeNamespaceStage1ItemKind::TraitAlias(scope_path) => type_or_descend(
            TypeNamespaceStage1ItemKind::TraitAlias(scope_path.clone()),
            ctx,
        ),
        TypeNamespaceStage1ItemKind::ExternCrate(package_id) => {
            module_path_or_descend(ScopePath::new_package_root(package_id.clone()), ctx)
        }
        TypeNamespaceStage1ItemKind::TypeAlias(scope_path) => type_or_descend(
            TypeNamespaceStage1ItemKind::TypeAlias(scope_path.clone()),
            ctx,
        ),
    }
}

/// Try to resolve the current segment against the namespaces of `scope` (and
/// the builtin type prelude). Returns `Ok(Some(_))` on success, `Ok(None)` if
/// the name isn't here (caller may walk to a parent scope), or an error if
/// the name was found but didn't fit `ctx.lookup_query`.
fn lookup_segment_in_scope(
    scope: &Scope,
    ctx: SegmentContext<'_>,
    from_glob_imports: bool,
    allow_prelude: bool,
    visited_scopes: &mut HashSet<ScopePath>,
) -> anyhow::Result<Option<ResolvedPath>> {
    if from_glob_imports {
        let mut candidates = Vec::new();
        for import in &scope.glob_imports {
            if visited_scopes.insert(import.base_scope.clone()) {
                let base_scope = ctx.interpreter.scopes.get(&import.base_scope)?;
                if let Some(output) =
                    lookup_segment_in_scope(base_scope, ctx, false, false, visited_scopes)?
                {
                    candidates.push((import, output));
                } else if let Some(output) =
                    lookup_segment_in_scope(base_scope, ctx, true, false, visited_scopes)?
                {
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
                return Err(error.into());
            }
        } else if let Some((_, resolved)) = candidates.pop() {
            return Ok(Some(resolved));
        } else {
            return Ok(None);
        }
    }
    // Always use type namespace for all segments except the last one.
    if !ctx.is_last_segment || ctx.namespace == NamespaceKind::Type {
        if let Some(item) = scope.type_namespace_stage1.get(&ctx.segment.ident) {
            if item.visibility.is_visible_in(ctx.original_scope_path) {
                return Ok(Some(resolve_type_ns_item(&item.kind, &scope.path, ctx)?));
            }
        }
        if ctx.is_first_segment && allow_prelude {
            // Search in extern prelude.
            let package_id = scope.path.package_id();
            if let Some(dep_package_id) = ctx
                .interpreter
                .scopes
                .extern_prelude(package_id)?
                .get(&ctx.segment.ident)
            {
                return Ok(Some(module_path_or_descend(
                    ScopePath::new_package_root(dep_package_id.clone()),
                    ctx,
                )?));
            }

            // Search in language prelude.
            if let Some(builtin_type) = parse_builtin_type(&ctx.segment.ident.to_string()) {
                return Ok(Some(resolve_builtin_type(builtin_type, ctx)?));
            }
        }
    } else {
        match ctx.namespace {
            NamespaceKind::Type => unreachable!("handled above"),
            NamespaceKind::Value => {
                if let Some(item) = scope.value_namespace_stage1.get(&ctx.segment.ident) {
                    if item.visibility.is_visible_in(ctx.original_scope_path) {
                        return Ok(Some(ResolvedPath::ValueNamespaceItem(item.kind.clone())));
                    }
                }
            }
            NamespaceKind::Macro => {
                if let Some(item) = scope.macro_namespace_stage1.get(&ctx.segment.ident) {
                    if item.visibility.is_visible_in(ctx.original_scope_path) {
                        return Ok(Some(ResolvedPath::MacroNamespaceItem(item.clone())));
                    }
                }
            }
        }
    }
    Ok(None)
}

/// Resolve a regular identifier path segment by searching `pos` and any
/// enclosing scopes (for the first segment) or just `pos` itself (otherwise).
fn resolve_regular_segment(
    context: &InterpreterContext,
    pos: &ScopePath,
    ctx: SegmentContext<'_>,
) -> anyhow::Result<ResolvedPath> {
    if let Some(output) = resolve_regular_segment_stage(context, pos, ctx, false)? {
        return Ok(output);
    }

    if let Some(output) = resolve_regular_segment_stage(context, pos, ctx, true)? {
        return Ok(output);
    }

    Err(unresolved_name_error(pos, ctx))
}

fn resolve_regular_segment_stage(
    context: &InterpreterContext,
    pos: &ScopePath,
    ctx: SegmentContext<'_>,
    from_glob_imports: bool,
) -> anyhow::Result<Option<ResolvedPath>> {
    if ctx.is_first_segment {
        let mut walker = context.scopes.walker(pos.clone());
        loop {
            let scope = walker.current()?;
            let mut visited_scopes = HashSet::new();
            if let Some(resolved) =
                lookup_segment_in_scope(scope, ctx, from_glob_imports, true, &mut visited_scopes)?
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
            lookup_segment_in_scope(scope, ctx, from_glob_imports, true, &mut visited_scopes)?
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
    module_path_or_descend(parent.current_module_or_root(), ctx)
}

pub fn resolve_path(
    context: &InterpreterContext,
    original_scope_path: &ScopePath,
    path: &syn::Path,
    namespace: NamespaceKind,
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
            next_segment: path.segments.iter().nth(segment_index + 1),
            is_first_segment: segment_index == 0,
            is_last_segment: segment_index + 1 == segment_count,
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
                module_path_or_descend(original_scope_path.package_root(), ctx)?
            }
            "self" => {
                // `self` is not allowed in the middle of path.
                ensure_keyword_is_first_segment(ctx.is_first_segment, segment)?;
                // `::self` is not allowed.
                ensure_no_leading_colon(path, segment)?;
                // `super` is allowed after `self` (super_allowed stays at true).
                module_path_or_descend(original_scope_path.current_module_or_root(), ctx)?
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
                        module_path_or_descend(
                            ScopePath::new_package_root(dep_package_id.clone()),
                            ctx,
                        )?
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
                    TypeNamespaceStage1ItemKind::ExternCrate(package_id) => {
                        ScopePath::new_package_root(package_id)
                    }
                    TypeNamespaceStage1ItemKind::Module(scope_path) => scope_path,
                    TypeNamespaceStage1ItemKind::Enum(item) => item.scope_path,
                    TypeNamespaceStage1ItemKind::Struct(item) => item.scope_path,
                    TypeNamespaceStage1ItemKind::Union(scope_path) => scope_path,
                    TypeNamespaceStage1ItemKind::Trait(item) => item.scope_path,
                    TypeNamespaceStage1ItemKind::TraitAlias(scope_path) => scope_path,
                    TypeNamespaceStage1ItemKind::TypeAlias(scope_path) => scope_path,
                    TypeNamespaceStage1ItemKind::PrimitiveType(type_) => {
                        if let Some(scope) = type_.type_scope() {
                            scope
                        } else {
                            bail!("cannot descend into primitive type `{}`", type_);
                        }
                    }
                    TypeNamespaceStage1ItemKind::EnumVariant(_) => {
                        bail!("cannot descend into enum variant");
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
