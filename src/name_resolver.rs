use {
    crate::{
        context::InterpreterContext,
        definitions::{EnumVariantDefinition, ModuleDefinition, StructDefinition},
        error::{Error, ErrorId, unsupported},
        scope::{
            NamespaceKind, Scope, ScopePath, ScopePathComponent, TypeNamespaceItem,
            ValueNamespaceItem,
        },
        trait_::TraitDefinition,
        type_::Type,
        value::{FnValue, ValueBox},
    },
    anyhow::{Context, bail, ensure},
    syn::spanned::Spanned,
};

pub fn resolve_path_as_enum_variant(
    context: &InterpreterContext,
    from_scope_path: &ScopePath,
    path: &syn::Path,
) -> anyhow::Result<EnumVariantDefinition> {
    let resolved_path = resolve_path(context, from_scope_path, path, LookupQuery::EnumVariant)?;
    if let ResolvedPath::TypeNamespaceItem(TypeNamespaceItem::EnumVariant(v)) = resolved_path {
        Ok(v)
    } else {
        bail!("path as enum variant resolved to {resolved_path:?}")
    }
}

pub fn resolve_path_as_type(
    context: &InterpreterContext,
    from_scope_path: &ScopePath,
    path: &syn::Path,
) -> anyhow::Result<Type> {
    let resolved_path = resolve_path(context, from_scope_path, path, LookupQuery::Type)?;
    if let ResolvedPath::TypeNamespaceItem(type_) = resolved_path {
        match type_ {
            TypeNamespaceItem::Enum(enum_definition) => Ok(Type::Enum(enum_definition)),
            TypeNamespaceItem::Struct(struct_definition) => Ok(Type::Struct(struct_definition)),
            TypeNamespaceItem::PrimitiveType(type_) => Ok(type_),
            TypeNamespaceItem::Module(_)
            | TypeNamespaceItem::Trait(_)
            | TypeNamespaceItem::EnumVariant(_) => {
                bail!("path as type resolved to {type_:?}")
            }
        }
    } else {
        bail!("path as type resolved to {resolved_path:?}")
    }
}

pub enum StructVariantOrUnion {
    Struct(StructDefinition),
    EnumVariant(EnumVariantDefinition),
    // Unions are not supported yet.
}

pub fn resolve_path_as_struct_variant_or_union(
    context: &InterpreterContext,
    from_scope_path: &ScopePath,
    path: &syn::Path,
) -> anyhow::Result<StructVariantOrUnion> {
    let resolved_path = resolve_path(
        context,
        from_scope_path,
        path,
        LookupQuery::StructVariantOrUnion,
    )?;
    match resolved_path {
        ResolvedPath::TypeNamespaceItem(TypeNamespaceItem::Struct(d)) => {
            Ok(StructVariantOrUnion::Struct(d))
        }
        ResolvedPath::TypeNamespaceItem(TypeNamespaceItem::EnumVariant(v)) => {
            Ok(StructVariantOrUnion::EnumVariant(v))
        }
        _ => bail!("path as type or enum variant resolved to {resolved_path:?}"),
    }
}

pub fn resolve_path_as_trait(
    context: &InterpreterContext,
    from_scope_path: &ScopePath,
    path: &syn::Path,
) -> anyhow::Result<TraitDefinition> {
    let resolved_path = resolve_path(context, from_scope_path, path, LookupQuery::Trait)?;
    if let ResolvedPath::TypeNamespaceItem(TypeNamespaceItem::Trait(trait_)) = resolved_path {
        Ok(trait_)
    } else {
        bail!("path as trait resolved to {resolved_path:?}")
    }
}

pub fn resolve_path_as_value(
    context: &InterpreterContext,
    from_scope_path: &ScopePath,
    path: &syn::Path,
) -> anyhow::Result<ValueBox> {
    let resolved_path = resolve_path(
        context,
        from_scope_path,
        path,
        LookupQuery::Namespace(NamespaceKind::Value),
    )?;
    match resolved_path {
        ResolvedPath::TypeNamespaceItem(TypeNamespaceItem::Module(_)) => {
            bail!("path as value resolved to module")
        }
        ResolvedPath::TypeNamespaceItem(TypeNamespaceItem::Enum(_))
        | ResolvedPath::TypeNamespaceItem(TypeNamespaceItem::PrimitiveType(_))
        | ResolvedPath::TypeNamespaceItem(TypeNamespaceItem::Struct(_)) => {
            bail!("path as value resolved to type")
        }
        ResolvedPath::TypeNamespaceItem(TypeNamespaceItem::Trait(_)) => {
            bail!("path as value resolved to trait")
        }
        ResolvedPath::TypeNamespaceItem(TypeNamespaceItem::EnumVariant(_)) => {
            bail!("path as value resolved to enum variant")
        }
        ResolvedPath::ValueNamespaceItem(ValueNamespaceItem::Function(definition)) => {
            Ok(ValueBox::new(FnValue(*definition)))
        }
        ResolvedPath::ValueNamespaceItem(ValueNamespaceItem::UnitStruct(struct_definition)) => {
            Ok(ValueBox::new(
                struct_definition
                    .create_unit_value()
                    .context("non-unit struct in ")?,
            ))
        }
        ResolvedPath::ValueNamespaceItem(ValueNamespaceItem::UnitVariant(variant_definition)) => {
            Ok(ValueBox::new(
                variant_definition
                    .create_unit_value()
                    .context("non-unit struct in ")?,
            ))
        }
    }
}

#[derive(Debug, Clone)]
#[allow(clippy::large_enum_variant)]
pub enum ResolvedPath {
    TypeNamespaceItem(TypeNamespaceItem),
    ValueNamespaceItem(ValueNamespaceItem),
}

impl ResolvedPath {
    pub fn description_for_error(&self) -> String {
        match self {
            ResolvedPath::TypeNamespaceItem(TypeNamespaceItem::Module(definition)) => {
                let scope_path = &definition.scope_path;
                if scope_path.is_package_root() {
                    if scope_path.package_id().display() == "crate" {
                        "crate root module".to_owned()
                    } else {
                        format!("crate `{}`", scope_path.package_id().display())
                    }
                } else {
                    format!("module `{scope_path}`")
                }
            }
            ResolvedPath::TypeNamespaceItem(TypeNamespaceItem::Struct(type_)) => format!("{type_}"),
            ResolvedPath::TypeNamespaceItem(TypeNamespaceItem::Enum(type_)) => format!("{type_}"),
            ResolvedPath::TypeNamespaceItem(TypeNamespaceItem::PrimitiveType(type_)) => {
                format!("primitive type {type_}")
            }
            ResolvedPath::TypeNamespaceItem(TypeNamespaceItem::Trait(trait_)) => {
                format!("trait `{}`", trait_.syn_item.ident)
            }
            ResolvedPath::ValueNamespaceItem(ValueNamespaceItem::Function(definition)) => {
                format!("function `{}`", definition.ident)
            }
            ResolvedPath::ValueNamespaceItem(ValueNamespaceItem::UnitStruct(definition)) => {
                format!("struct `{}`", definition.ident())
            }
            ResolvedPath::ValueNamespaceItem(ValueNamespaceItem::UnitVariant(variant))
            | ResolvedPath::TypeNamespaceItem(TypeNamespaceItem::EnumVariant(variant)) => {
                format!(
                    "enum variant `{}::{}`",
                    variant.enum_().ident(),
                    variant.ident()
                )
            }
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

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum LookupQuery {
    /// Looking for any items that can be imported.
    ///
    /// See [https://doc.rust-lang.org/reference/items/use-declarations.html?highlight=use#r-items.use.path].
    Namespace(NamespaceKind),
    /// Looking for a module, e.g. for `pub(in ...)`.
    #[expect(dead_code)]
    Module,
    /// Looking for a type, e.g. `fn x() -> ...`.
    Type,
    /// Looking for a trait, e.g. `impl ... for u32 {}`.
    Trait,
    /// Looking for enum variant, e.g. in match pattern.
    EnumVariant,
    /// Either type or enum variant, e.g. `let x = ... { a: 1 };`
    StructVariantOrUnion,
}

impl LookupQuery {
    fn text_for_error(&self) -> &str {
        match self {
            LookupQuery::Type => "type",
            LookupQuery::Trait => "trait",
            LookupQuery::Namespace(namespace) => match namespace {
                NamespaceKind::Type => "type namespace item",
                NamespaceKind::Value => "value namespace item",
                NamespaceKind::Macro => "macro",
            },
            LookupQuery::Module => "module",
            LookupQuery::EnumVariant => "enum variant",
            LookupQuery::StructVariantOrUnion => "struct, variant or union",
        }
    }

    fn matches(&self, resolved: &ResolvedPath) -> bool {
        match self {
            LookupQuery::Module => matches!(
                resolved,
                ResolvedPath::TypeNamespaceItem(TypeNamespaceItem::Module(_))
            ),
            LookupQuery::Type => matches!(
                resolved,
                ResolvedPath::TypeNamespaceItem(
                    TypeNamespaceItem::Enum(_)
                        | TypeNamespaceItem::Struct(_)
                        | TypeNamespaceItem::PrimitiveType(_)
                )
            ),
            LookupQuery::Trait => matches!(
                resolved,
                ResolvedPath::TypeNamespaceItem(TypeNamespaceItem::Trait(_))
            ),
            LookupQuery::EnumVariant => matches!(
                resolved,
                ResolvedPath::TypeNamespaceItem(TypeNamespaceItem::EnumVariant(_))
            ),
            LookupQuery::StructVariantOrUnion => {
                matches!(
                    resolved,
                    ResolvedPath::TypeNamespaceItem(
                        TypeNamespaceItem::Struct(_) | TypeNamespaceItem::EnumVariant(_)
                    )
                )
            }
            LookupQuery::Namespace(NamespaceKind::Type) => {
                matches!(resolved, ResolvedPath::TypeNamespaceItem(_))
            }
            LookupQuery::Namespace(NamespaceKind::Value) => {
                matches!(resolved, ResolvedPath::ValueNamespaceItem(_))
            }
            LookupQuery::Namespace(NamespaceKind::Macro) => false,
        }
    }
}

fn expected_x_got_y_error(found: &str, ctx: SegmentContext<'_>) -> anyhow::Error {
    let error_id = match ctx.lookup_query {
        LookupQuery::Type => ErrorId::ExpectedType,
        LookupQuery::Trait => ErrorId::ExpectedTrait,
        LookupQuery::Module => ErrorId::ExpectedModule,
        LookupQuery::EnumVariant => ErrorId::ExpectedEnumVariant,
        LookupQuery::StructVariantOrUnion => ErrorId::ExpectedStructVariantOrUnion,
        LookupQuery::Namespace(namespace) => match namespace {
            NamespaceKind::Type => ErrorId::ExpectedType,
            NamespaceKind::Value => ErrorId::ExpectedValue,
            NamespaceKind::Macro => ErrorId::Unsupported,
        },
    };
    let expected_text = ctx.lookup_query.text_for_error();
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

/// Outcome of resolution of a single path segment.
enum ResolvedSegment {
    /// The path continues; the next segment will be resolved within this scope.
    Scope(ScopePath),
    /// The path is fully resolved; this is the final result.
    Output(ResolvedPath),
}

/// Per-segment context.
#[derive(Clone, Copy)]
struct SegmentContext<'a> {
    interpreter: &'a InterpreterContext,
    /// The whole path being resolved (used for error reporting).
    path: &'a syn::Path,
    /// What kind of item the caller is looking up.
    lookup_query: LookupQuery,
    /// The current segment.
    segment: &'a syn::PathSegment,
    /// The segment following `segment`, if any.
    next_segment: Option<&'a syn::PathSegment>,
    is_first_segment: bool,
    is_last_segment: bool,
}

impl SegmentContext<'_> {
    /// True when the namespace lookup for this segment goes through the type
    /// namespace; false means the value namespace.
    fn use_type_namespace(self) -> bool {
        if self.is_last_segment {
            !matches!(
                self.lookup_query,
                LookupQuery::Namespace(NamespaceKind::Value)
            )
        } else {
            true
        }
    }
}

/// Produces `Output(output)` if `ctx.lookup_query` matches the resolved item;
/// otherwise an "expected X, found Y" error.
fn check_item_kind(
    output: ResolvedPath,
    ctx: SegmentContext<'_>,
) -> anyhow::Result<ResolvedSegment> {
    if ctx.lookup_query.matches(&output) {
        Ok(ResolvedSegment::Output(output))
    } else {
        Err(expected_x_got_y_error(&output.description_for_error(), ctx))
    }
}

fn module_path_or_descend(
    new_pos: ScopePath,
    ctx: SegmentContext<'_>,
) -> anyhow::Result<ResolvedSegment> {
    if ctx.is_last_segment {
        let module = ctx.interpreter.scopes.module(&new_pos)?;
        check_item_kind(
            ResolvedPath::TypeNamespaceItem(TypeNamespaceItem::Module(module)),
            ctx,
        )
    } else {
        Ok(ResolvedSegment::Scope(new_pos))
    }
}

/// Handle a path segment that points at a module:
/// either output it (if last segment) or descend into it as the next scope.
fn module_or_descend(
    module: &ModuleDefinition,
    ctx: SegmentContext<'_>,
) -> anyhow::Result<ResolvedSegment> {
    if ctx.is_last_segment {
        check_item_kind(
            ResolvedPath::TypeNamespaceItem(TypeNamespaceItem::Module(module.clone())),
            ctx,
        )
    } else {
        Ok(ResolvedSegment::Scope(module.scope_path.clone()))
    }
}

/// Handle a path segment that points at a type (enum, struct, trait):
/// either output the given `ResolvedPath` (if last segment), or descend into the
/// type's scope so that the rest of the path resolves inside it.
fn type_or_descend(
    scope_path: &ScopePath,
    output: ResolvedPath,
    ctx: SegmentContext<'_>,
) -> anyhow::Result<ResolvedSegment> {
    if ctx.is_last_segment {
        check_item_kind(output, ctx)
    } else {
        Ok(ResolvedSegment::Scope(
            scope_path.join(ScopePathComponent::Type(ctx.segment.ident.clone())),
        ))
    }
}

/// Handle a path segment that points at a "leaf" item: one that cannot have
/// further segments after it (functions, unit structs/variants, enum variants).
fn leaf_or_descend(
    output: ResolvedPath,
    ctx: SegmentContext<'_>,
) -> anyhow::Result<ResolvedSegment> {
    debug_assert!(
        ctx.is_last_segment,
        "leaf items only ever appear as the last path segment"
    );
    check_item_kind(output, ctx)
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
        _ => return None,
    })
}

fn resolve_builtin_type(type_: Type, ctx: SegmentContext<'_>) -> anyhow::Result<ResolvedSegment> {
    if !ctx.is_last_segment {
        // TODO: support things like `u32::MAX`.
        return Err(unsupported(ctx.path, "path nested into primitive type").into());
    }
    check_item_kind(
        ResolvedPath::TypeNamespaceItem(TypeNamespaceItem::PrimitiveType(type_)),
        ctx,
    )
}

fn resolve_type_ns_item(
    item: &TypeNamespaceItem,
    scope_path: &ScopePath,
    ctx: SegmentContext<'_>,
) -> anyhow::Result<ResolvedSegment> {
    match item {
        TypeNamespaceItem::Module(module) => module_or_descend(module, ctx),
        TypeNamespaceItem::Enum(enum_definition) => type_or_descend(
            scope_path,
            ResolvedPath::TypeNamespaceItem(TypeNamespaceItem::Enum(enum_definition.clone())),
            ctx,
        ),
        TypeNamespaceItem::EnumVariant(variant) => {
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
            leaf_or_descend(
                ResolvedPath::TypeNamespaceItem(TypeNamespaceItem::EnumVariant(variant.clone())),
                ctx,
            )
        }
        TypeNamespaceItem::Struct(struct_definition) => type_or_descend(
            scope_path,
            ResolvedPath::TypeNamespaceItem(TypeNamespaceItem::Struct(struct_definition.clone())),
            ctx,
        ),
        TypeNamespaceItem::PrimitiveType(type_) => type_or_descend(
            scope_path,
            ResolvedPath::TypeNamespaceItem(TypeNamespaceItem::PrimitiveType(type_.clone())),
            ctx,
        ),
        TypeNamespaceItem::Trait(trait_) => type_or_descend(
            scope_path,
            ResolvedPath::TypeNamespaceItem(TypeNamespaceItem::Trait(trait_.clone())),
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
) -> anyhow::Result<Option<ResolvedSegment>> {
    if ctx.use_type_namespace() {
        if let Some(item) = scope.type_namespace.get(&ctx.segment.ident) {
            return Ok(Some(resolve_type_ns_item(item, &scope.path, ctx)?));
        }
        if ctx.is_first_segment {
            // Search in extern prelude.
            let package_id = scope.path.package_id();
            if let Some(dep_package_id) = ctx
                .interpreter
                .scopes
                .extern_prelude(package_id)?
                .get(&ctx.segment.ident.to_string())
            {
                let module = ctx.interpreter.scopes.root_module(dep_package_id)?;
                return Ok(Some(module_or_descend(&module, ctx)?));
            }

            // Search in language prelude.
            if let Some(builtin_type) = parse_builtin_type(&ctx.segment.ident.to_string()) {
                return Ok(Some(resolve_builtin_type(builtin_type, ctx)?));
            }
        }
    } else if let Some(item) = scope.value_namespace.get(&ctx.segment.ident) {
        return Ok(Some(leaf_or_descend(
            ResolvedPath::ValueNamespaceItem(item.clone()),
            ctx,
        )?));
    }
    Ok(None)
}

/// Resolve a regular identifier path segment by searching `pos` and any
/// enclosing scopes (for the first segment) or just `pos` itself (otherwise).
fn resolve_regular_segment(
    context: &InterpreterContext,
    pos: &ScopePath,
    ctx: SegmentContext<'_>,
) -> anyhow::Result<ResolvedSegment> {
    if ctx.is_first_segment {
        let mut walker = context.scopes.walker(pos.clone());
        loop {
            let scope = walker.current()?;
            if let Some(resolved) = lookup_segment_in_scope(scope, ctx)? {
                return Ok(resolved);
            }
            let scope_path = scope.path.clone();
            // Items brought in scope outside of the current module are not
            // visible inside the module — stop once we've walked up to one.
            if walker.current_path().is_module() || !walker.go_to_parent() {
                return Err(unresolved_name_error(&scope_path, ctx));
            }
        }
    } else {
        let scope = context.scopes.get(pos)?;
        if let Some(resolved) = lookup_segment_in_scope(scope, ctx)? {
            Ok(resolved)
        } else {
            Err(unresolved_name_error(&scope.path, ctx))
        }
    }
}

fn resolve_super_segment(
    pos: ScopePath,
    super_allowed: bool,
    ctx: SegmentContext<'_>,
) -> anyhow::Result<ResolvedSegment> {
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
    from_scope_path: &ScopePath,
    path: &syn::Path,
    lookup_query: LookupQuery,
) -> anyhow::Result<ResolvedPath> {
    let mut pos = from_scope_path.clone();

    // Allowed path forms with `super`:
    // * `self::super::super::...`
    // * `super::super::...`
    // Following a regular path segment with `super` is not allowed.
    let mut super_allowed = true;

    let segment_count = path.segments.len();
    for (segment_index, segment) in path.segments.iter().enumerate() {
        let ctx = SegmentContext {
            interpreter: context,
            path,
            lookup_query,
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
                module_path_or_descend(from_scope_path.package_root(), ctx)?
            }
            "self" => {
                // `self` is not allowed in the middle of path.
                ensure_keyword_is_first_segment(ctx.is_first_segment, segment)?;
                // `::self` is not allowed.
                ensure_no_leading_colon(path, segment)?;
                // `super` is allowed after `self` (super_allowed stays at true).
                module_path_or_descend(from_scope_path.current_module_or_root(), ctx)?
            }
            "Self" => {
                // `Self` is not allowed in the middle of path.
                ensure_keyword_is_first_segment(ctx.is_first_segment, segment)?;
                // `::Self` is not allowed.
                ensure_no_leading_colon(path, segment)?;
                return Err(unsupported(&segment.arguments, "path starting with Self").into());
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
                    let package_id = from_scope_path.package_id();
                    if let Some(dep_package_id) = ctx
                        .interpreter
                        .scopes
                        .extern_prelude(package_id)?
                        .get(&ctx.segment.ident.to_string())
                    {
                        let module = ctx.interpreter.scopes.root_module(dep_package_id)?;
                        module_or_descend(&module, ctx)?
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

        match resolved {
            ResolvedSegment::Scope(scope_path) => {
                assert!(!ctx.is_last_segment);
                pos = scope_path;
            }
            ResolvedSegment::Output(resolved_path) => {
                assert!(ctx.is_last_segment);
                return Ok(resolved_path);
            }
        }
    }
    unreachable!("last iteration should return ResolvedSegment::Output")
}
