use {
    crate::{
        bail,
        definitions::TraitImpl,
        ensure,
        error::{Error, ErrorId, ErrorLevel, Result, WithErrSpan, unsupported},
        namespace::{NamespaceKind, TypeNamespaceItemKind},
        packages::Definitions,
        path_resolver::{
            PathContext,
            errors::{
                ensure_keyword_is_first_segment, ensure_no_leading_colon, expected_x_got_y_error,
            },
            types::{ResolutionPos, ResolvedPath, SegmentContext},
        },
        scope::ScopeKind,
        scope_path::{ScopePath, ScopePathComponent},
        type_::Type,
    },
    syn::spanned::Spanned,
};

/// Fetches the type of `Self` in the specified scope.
///
/// Inside enum and struct declarations, `Self` is equal to the type of the enum/struct.
/// Inside trait declarations, `Self` is the trait's implicit type parameter.
/// Inside `impl` blocks, `Self` is the type that owns the implementation.
/// In other places, `Self` is not available.
///
/// An item declared inside a body is not one of those places: it gets no `Self` from the
/// item around it, for the same reason it gets none of its generic parameters.
fn self_type(
    context: Definitions<'_>,
    original_scope_path: &ScopePath,
    span: &impl Spanned,
    error_level: ErrorLevel,
) -> Result<Option<Type>> {
    let Some(SelfTypeScope {
        self_type,
        inherited,
        ..
    }) = self_type_scope(context, original_scope_path)?
    else {
        return Ok(None);
    };
    ensure!(
        inherited,
        Error::new(
            ErrorId::GenericParamFromOuterItem,
            span,
            "can't use `Self` from outer item",
            "use of `Self` from outer item",
            error_level,
        )
    );
    Ok(Some(self_type))
}

/// The trait impl whose `Self` is in effect at `original_scope_path`, if any.
pub fn enclosing_trait_impl<'a>(
    context: Definitions<'a>,
    original_scope_path: &ScopePath,
) -> Result<Option<&'a TraitImpl>> {
    Ok(self_type_scope(context, original_scope_path)?
        .filter(|self_scope| self_scope.inherited)
        .and_then(|self_scope| context.trait_impl_by_scope(&self_scope.scope_path)))
}

/// The innermost scope around `original_scope_path` that defines `Self`.
struct SelfTypeScope {
    scope_path: ScopePath,
    self_type: Type,
    /// Whether `original_scope_path` may use it: see [`self_type`].
    inherited: bool,
}

fn self_type_scope(
    context: Definitions<'_>,
    original_scope_path: &ScopePath,
) -> Result<Option<SelfTypeScope>> {
    let mut walker = context.item_graph.walker(original_scope_path.clone());
    loop {
        let scope = walker.current()?;
        if let Some(self_type) = &scope.self_type {
            return Ok(Some(SelfTypeScope {
                scope_path: walker.current_path().clone(),
                self_type: self_type.clone(),
                inherited: original_scope_path.inherits_params_from(walker.current_path()),
            }));
        }

        match scope.kind {
            ScopeKind::Type => {
                // An associated type takes `Self` from its `impl` or trait, as an associated function
                // does. A struct, an enum or a type alias is an item of its own.
                let is_associated_type = walker
                    .current_path()
                    .parent()
                    .and_then(|parent| parent.last().cloned())
                    .is_some_and(|parent| {
                        matches!(
                            parent,
                            ScopePathComponent::Impl(_) | ScopePathComponent::Trait(_)
                        )
                    });
                if !is_associated_type {
                    return Ok(None);
                }
            }
            ScopeKind::PackageRoot | ScopeKind::Module | ScopeKind::Impl | ScopeKind::Trait => {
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

fn resolve_super_segment(
    pos: ResolutionPos,
    super_allowed: bool,
    ctx: &mut SegmentContext<'_>,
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

fn resolve_self_type_segment(ctx: &mut SegmentContext<'_>) -> Result<ResolvedPath> {
    let self_type = self_type(
        ctx.interpreter
            .require_definitions(ctx.path, ctx.error_level)?,
        ctx.original_scope_path,
        &ctx.segment,
        ctx.error_level,
    )?
    .ok_or_else(|| {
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
                let definition = struct_
                    .struct_definition(
                        ctx.interpreter
                            .require_definitions(ctx.path, ctx.error_level)?,
                        ctx.knowns,
                        ctx.error_level,
                    )
                    .or_err_span(&ctx.path.span())?;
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

pub fn resolve_keyword_segment(
    ctx: &mut SegmentContext<'_>,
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
