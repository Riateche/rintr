use {
    crate::{
        bail,
        context::InterpreterContext,
        definitions::{
            ConstDefinition, EnumItem, EnumVariantDefinition, FunctionDefinition,
            ImplItemDefinition, StructDefinition, StructItem, StructVariantOrUnionDefinition,
            TraitInstance, TraitItem, TypeParameter,
        },
        ensure,
        error::{
            Context, Error, ErrorDetail, ErrorId, ErrorLevel, Result, VecErrorDetailExt,
            unsupported,
        },
        import::ResolvedGlobImport,
        namespace::{
            MacroNamespaceItem, NamespaceKind, TypeNamespaceItemKind, ValueNamespaceItemKind,
            Visibility,
        },
        scope::{Scope, ScopeKind},
        scope_path::{EnumVariantPath, ScopePath, ScopePathComponent},
        scopes::AssociatedItemQuery,
        type_::{EnumType, StructType, Type, UnresolvedAssociatedType},
        type_inference::syn_type_to_type,
    },
    derive_more::From,
    indexmap::IndexMap,
    itertools::{EitherOrBoth, Itertools},
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
    std::collections::HashSet,
    syn::spanned::Spanned,
};

/// Place where the path is being used.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PathContext {
    /// Item declarations, expressions, etc.
    Regular,
    /// Import statements.
    Import,
    /// `pub(in ...)` specifier.
    VisibilitySpecifier,
}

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

/// Convert `syn::Path` (optionally with `syn::QSelf`) to `Type`.
///
/// Path is resolved relative to `original_scope_path`.
pub fn resolve_path_as_type(
    context: &InterpreterContext,
    original_scope_path: &ScopePath,
    qself: Option<&syn::QSelf>,
    path: &syn::Path,
    path_context: PathContext,
    error_level: ErrorLevel,
) -> Result<Type> {
    let mut args = ResolvePathSingleStageArgs {
        context,
        original_scope_path,
        qself,
        path,
        path_context,
        namespace: NamespaceKind::Type,
        error_level: ErrorLevel::Minimal,
    };
    match resolve_path_as_type_both_stages(args.reborrow()) {
        Ok(value) => Ok(value),
        Err(err) => {
            // Fetch detailed error if requested.
            if error_level == ErrorLevel::Minimal {
                return Err(err);
            }
            args.error_level = error_level;
            match resolve_path_as_type_both_stages(args) {
                // TODO: this can happen if error was due to trait or impl resolution failure
                Ok(output) => bail!(
                    error_level,
                    "unexpected success on diagnostics run\n\
                    previously errored with: {err}\n\
                    new output: {output:?}"
                ),
                Err(err) => Err(err),
            }
        }
    }
}

/// Try to resolve path as type in normal mode; if that fails, retry in lang prelude fallback mode.
fn resolve_path_as_type_both_stages(mut args: ResolvePathSingleStageArgs<'_>) -> Result<Type> {
    let result = resolve_path_as_type_single_stage(args.reborrow(), ResolveStage::Normal);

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
    mut args: ResolvePathSingleStageArgs<'_>,
    stage: ResolveStage,
) -> Result<Type> {
    let error_level = args.error_level;
    let resolved = resolve_path_single_stage(args.reborrow(), stage)?;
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

/// Convert `syn::Path` to a module scope path.
///
/// Path is resolved relative to `original_scope_path`.
pub fn resolve_path_as_module(
    context: &InterpreterContext,
    original_scope_path: &ScopePath,
    path: &syn::Path,
    path_context: PathContext,
    error_level: ErrorLevel,
) -> Result<ScopePath> {
    let resolved = resolve_path(
        context,
        original_scope_path,
        None,
        path,
        NamespaceKind::Type,
        path_context,
        error_level,
    )?;
    match resolved {
        ResolvedPath::TypeNamespaceItem(resolved) => match resolved {
            TypeNamespaceItemKind::Module(path) => Ok(path),
            _ => Err(expected_x_got_y_error(
                ErrorId::ExpectedModule,
                "module",
                &resolved.description_for_error(),
                path,
                error_level,
            )),
        },
        ResolvedPath::ValueNamespaceItem(_)
        | ResolvedPath::MacroNamespaceItem(_)
        | ResolvedPath::Trait(_)
        | ResolvedPath::Type(_)
        | ResolvedPath::EnumVariant(_)
        | ResolvedPath::Function(_)
        | ResolvedPath::ImplItem(_) => {
            bail!(
                error_level,
                "requested resolve path as module, got {resolved:?}"
            );
        }
    }
}

/// Convert `syn::Path` to an item that can appear in a struct constructor or struct pattern.
///
/// Path is resolved relative to `original_scope_path`.
pub fn resolve_path_as_struct_variant_or_union(
    context: &InterpreterContext,
    original_scope_path: &ScopePath,
    qself: Option<&syn::QSelf>,
    path: &syn::Path,
    path_context: PathContext,
    error_level: ErrorLevel,
) -> Result<StructVariantOrUnionDefinition> {
    let resolved = resolve_path(
        context,
        original_scope_path,
        qself,
        path,
        NamespaceKind::Type,
        path_context,
        error_level,
    )?;
    match &resolved {
        ResolvedPath::TypeNamespaceItem(resolved) => match resolved {
            TypeNamespaceItemKind::Struct(item) => Ok(StructVariantOrUnionDefinition::Struct(
                struct_to_type(context, item, false, error_level)?.struct_definition(
                    context,
                    &path.span(),
                    error_level,
                )?,
            )),
            TypeNamespaceItemKind::EnumVariant(item) => {
                let enum_item = context.scopes.enum_item(&item.path().enum_scope)?;
                Ok(StructVariantOrUnionDefinition::Variant(
                    enum_item
                        .definition(context, error_level)?
                        .variant(item.ident())?,
                ))
            }
            _ => Err(expected_x_got_y_error(
                ErrorId::ExpectedStructVariantOrUnion,
                "struct, variant or union",
                &resolved.description_for_error(),
                path,
                error_level,
            )),
        },
        ResolvedPath::Type(type_) => match type_ {
            Type::Struct(struct_type) => Ok(StructVariantOrUnionDefinition::Struct(
                struct_type.struct_definition(context, &path.span(), error_level)?,
            )),
            _ => Err(expected_x_got_y_error(
                ErrorId::ExpectedStructVariantOrUnion,
                "struct, variant or union",
                &resolved.description_for_error(),
                path,
                error_level,
            )),
        },
        ResolvedPath::EnumVariant(variant) => {
            Ok(StructVariantOrUnionDefinition::Variant(variant.clone()))
        }
        ResolvedPath::ValueNamespaceItem(_)
        | ResolvedPath::MacroNamespaceItem(_)
        | ResolvedPath::Trait(_)
        | ResolvedPath::Function(_)
        | ResolvedPath::ImplItem(_) => {
            bail!(
                error_level,
                "requested resolve path a struct, variant or union, got {resolved:?}"
            );
        }
    }
}

/// Convert `syn::Path` to a trait.
///
/// Path is resolved relative to `original_scope_path`.
pub fn resolve_path_as_trait(
    context: &InterpreterContext,
    original_scope_path: &ScopePath,
    path: &syn::Path,
    self_type: &Type,
    path_context: PathContext,
    error_level: ErrorLevel,
) -> Result<TraitInstance> {
    let resolved = resolve_path(
        context,
        original_scope_path,
        None,
        path,
        NamespaceKind::Type,
        path_context,
        error_level,
    )?;
    match resolved {
        ResolvedPath::TypeNamespaceItem(resolved) => match resolved {
            TypeNamespaceItemKind::Trait(item) => {
                trait_to_instance(context, item, self_type, true, error_level)
            }
            _ => Err(expected_x_got_y_error(
                ErrorId::ExpectedTrait,
                "trait",
                &resolved.description_for_error(),
                path,
                error_level,
            )),
        },
        ResolvedPath::Trait(instance) => Ok(instance),
        ResolvedPath::ValueNamespaceItem(_)
        | ResolvedPath::MacroNamespaceItem(_)
        | ResolvedPath::Type(_)
        | ResolvedPath::EnumVariant(_)
        | ResolvedPath::Function(_)
        | ResolvedPath::ImplItem(_) => {
            bail!(
                error_level,
                "requested resolve path as trait, got {resolved:?}"
            );
        }
    }
}

#[derive(Debug, Clone, PartialEq, From)]
pub enum ValueDefinition {
    Function(FunctionDefinition),
    Struct(StructDefinition),
    Variant(EnumVariantDefinition),
    Const(ConstDefinition),
}

/// Convert `syn::Path` to an item that can be used in value position.
///
/// Path is resolved relative to `original_scope_path`.
pub fn resolve_path_as_value_definition(
    context: &InterpreterContext,
    from_scope_path: &ScopePath,
    qself: Option<&syn::QSelf>,
    path: &syn::Path,
    error_level: ErrorLevel,
) -> Result<ValueDefinition> {
    let resolved = resolve_path(
        context,
        from_scope_path,
        qself,
        path,
        NamespaceKind::Value,
        PathContext::Regular,
        error_level,
    )?;
    match resolved {
        ResolvedPath::ValueNamespaceItem(item) => match item {
            ValueNamespaceItemKind::Function(item) => {
                Ok(item.definition(context, error_level)?.into())
            }
            ValueNamespaceItemKind::Struct(item) => {
                Ok(item.definition(context, error_level)?.into())
            }
            ValueNamespaceItemKind::Variant(item) => {
                Ok(item.definition(context, error_level)?.into())
            }
            ValueNamespaceItemKind::Const(item) => {
                Ok(item.definition(context, error_level)?.into())
            }
            ValueNamespaceItemKind::Static(_) => Err(unsupported(path, "static item", error_level)),
        },
        ResolvedPath::ImplItem(item) => match item {
            ImplItemDefinition::Method(definition) => Ok(definition.as_function().clone().into()),
            ImplItemDefinition::Const(definition) => Ok(definition.into()),
            ImplItemDefinition::Type(..) => {
                bail!(
                    error_level,
                    "requested resolve path as value, got associated type"
                )
            }
        },
        ResolvedPath::Function(value) => Ok(value.into()),
        ResolvedPath::Type(type_) => match type_ {
            Type::Struct(type_) => Ok(type_
                .struct_definition(context, &path.span(), error_level)?
                .into()),
            _ => bail!(
                error_level,
                "requested resolve path as value, got {type_:?}"
            ),
        },
        ResolvedPath::EnumVariant(variant) => Ok(variant.into()),
        ResolvedPath::TypeNamespaceItem(_)
        | ResolvedPath::MacroNamespaceItem(_)
        | ResolvedPath::Trait(_) => {
            bail!(
                error_level,
                "requested resolve path as value, got {resolved:?}"
            );
        }
    }
}

pub fn resolve_path_as_import(
    context: &InterpreterContext,
    original_scope_path: &ScopePath,
    path: &syn::Path,
    namespace: NamespaceKind,
    error_level: ErrorLevel,
) -> Result<ResolvedImportPath> {
    let resolved = resolve_path(
        context,
        original_scope_path,
        None,
        path,
        namespace,
        PathContext::Import,
        error_level,
    )?;
    match resolved {
        ResolvedPath::TypeNamespaceItem(item) => Ok(ResolvedImportPath::TypeNamespaceItem(item)),
        ResolvedPath::ValueNamespaceItem(item) => Ok(ResolvedImportPath::ValueNamespaceItem(item)),
        ResolvedPath::MacroNamespaceItem(item) => Ok(ResolvedImportPath::MacroNamespaceItem(item)),
        ResolvedPath::Type(type_) => match type_ {
            Type::Numeric(_) | Type::Str | Type::Never => Ok(
                ResolvedImportPath::TypeNamespaceItem(TypeNamespaceItemKind::PrimitiveType(type_)),
            ),
            Type::Slice { .. }
            | Type::Tuple(_)
            | Type::Enum(..)
            | Type::Struct(..)
            | Type::Fn(..)
            | Type::Ref { .. }
            | Type::RefMut { .. }
            | Type::DeferredDeref { .. }
            | Type::GenericParameter(..)
            | Type::AssociatedType(_)
            | Type::Unknown(_)
            | Type::Infer => {
                bail!(
                    ErrorLevel::Detailed,
                    "requested resolve path as import, got {type_:?}"
                )
            }
        },
        ResolvedPath::Trait(_)
        | ResolvedPath::EnumVariant(_)
        | ResolvedPath::ImplItem(_)
        | ResolvedPath::Function(_) => {
            bail!(
                error_level,
                "requested resolve path as import, got {resolved:?}"
            );
        }
    }
}

fn expected_x_got_y_error(
    error_id: ErrorId,
    expected: &str,
    found: &str,
    path: &syn::Path,
    error_level: ErrorLevel,
) -> Error {
    Error::new(
        error_id,
        path,
        format!("expected {expected}, provided {found}"),
        format!("not a {expected}"),
        error_level,
    )
}

/// Output of `resolve_path`.
///
/// In general, one of `TypeNamespaceItem`, `ValueNamespaceItem`, or `MacroNamespaceItem`
/// is returned if possible. These 3 variants are also the only ones allowed for `Import`
/// and `VisibilitySpecifier` contexts.
///
/// Other variants are used when the referenced entity is not a namespace item at all (e.g. `Self`)
/// or if the path contains type parameter values.
#[derive(Debug, Clone, PartialEq)]
#[allow(
    clippy::enum_variant_names,
    reason = "just Type as variant name would be confusing because it's not just types"
)]
enum ResolvedPath {
    /// Path resolves to an item that participates in the type namespace
    /// (e.g. extern crate, module, enum, enum variant, struct, union, primitive type, trait).
    ///
    /// This variant can only be returned if `namespace: NamespaceKind::Type` was specified
    /// in the query.
    TypeNamespaceItem(TypeNamespaceItemKind),
    /// Path resolves to an item that participates in the value namespace
    /// (e.g. function, unit or function-like struct, unit or function-like enum variant,
    /// const or static item).
    ///
    /// This variant can only be returned if `namespace: NamespaceKind::Value` was specified
    /// in the query.
    ValueNamespaceItem(ValueNamespaceItemKind),
    /// Path resolves to a macro.
    ///
    /// This variant can only be returned if `namespace: NamespaceKind::Macro` was specified
    /// in the query.
    MacroNamespaceItem(MacroNamespaceItem),
    /// Path resolves to a type.
    ///
    /// This variant can only be returned for queries in `Type` or `Value` namespace.
    ///
    /// This variant is returned instead of `TypeNamespaceItem` if the path refers to one of the following:
    /// * A type parameter (which is not a type namespace item).
    /// * A primitive type from language prelude (which has no canonical type namespace item).
    /// * `Self` type (which can be any type at all,
    ///   and some of them cannot be represented as type namespace items).
    /// * Enum, enum variant, or struct with type parameter values specified (type namespace items do not carry
    ///   type parameter values).
    ///
    /// This variant is returned instead of `ValueNamespaceItem` if the path refers to `Self` type
    /// and that type is a unit or function-like struct.
    Type(Type),
    /// Path resolves to a trait.
    ///
    /// This variant can only be returned if `namespace: NamespaceKind::Type` was specified
    /// in the query.
    ///
    /// This variant is returned instead of `TypeNamespaceItem` if type parameter values
    /// are specified in the path.
    Trait(TraitInstance),
    /// Path resolves to a trait.
    ///
    /// This variant can only be returned for queries in `Type` or `Value` namespace.
    ///
    /// This variant is returned instead of `TypeNamespaceItem` or `ValueNamespaceItem`
    /// if type parameter values are specified in the path (either on the enum or on the variant).
    EnumVariant(EnumVariantDefinition),
    /// Path resolves to an item provided by an inherent `impl` or a trait impl.
    ///
    /// This variant can only be returned for queries in `Type` or `Value` namespace.
    /// The kind of returned item will always correspond to the requested namespace.
    ///
    /// It can only be returned if `path_context: PathContext::Regular` is specified.
    ImplItem(ImplItemDefinition),
    /// Path resolves to a function.
    ///
    /// This variant can only be returned if `namespace: NamespaceKind::Value` was specified
    /// in the query.
    ///
    /// This variant is returned instead of `ValueNamespaceItem` if type parameter values
    /// are specified in the path.
    Function(FunctionDefinition),
}

impl ResolvedPath {
    fn description_for_error(&self) -> String {
        match self {
            ResolvedPath::TypeNamespaceItem(item) => item.description_for_error(),
            ResolvedPath::ValueNamespaceItem(item) => item.description_for_error(),
            ResolvedPath::MacroNamespaceItem(item) => item.description_for_error(),
            ResolvedPath::Type(type_) => type_.description_for_error(),
            ResolvedPath::Trait(trait_) => trait_.description_for_error(),
            ResolvedPath::EnumVariant(variant) => variant.description_for_error(),
            ResolvedPath::ImplItem(item) => item.description_for_error(),
            ResolvedPath::Function(item) => format!("function `{}`", item.ident()),
        }
    }

    /// Convert `ResolvedPath` to `ResolutionPos` if possible.
    ///
    /// This function should never be called for the last segment.
    fn pos(&self, ctx: SegmentContext<'_>) -> Result<ResolutionPos> {
        let pos = match self {
            ResolvedPath::TypeNamespaceItem(item) => match item {
                TypeNamespaceItemKind::ExternCrate(package_id) => {
                    ResolutionPos::Scope(ScopePath::new_package_root(package_id.clone()))
                }
                TypeNamespaceItemKind::Module(scope_path) => {
                    ResolutionPos::Scope(scope_path.clone())
                }
                TypeNamespaceItemKind::Enum(item) => {
                    ResolutionPos::Scope(item.enum_scope_path().clone())
                }
                TypeNamespaceItemKind::Struct(item) => {
                    ResolutionPos::Scope(item.struct_scope_path().clone())
                }
                TypeNamespaceItemKind::Union(scope_path) => {
                    ResolutionPos::Scope(scope_path.clone())
                }
                TypeNamespaceItemKind::Trait(item) => {
                    ResolutionPos::Scope(item.trait_path().clone().into())
                }
                TypeNamespaceItemKind::TraitAlias(scope_path) => {
                    ResolutionPos::Scope(scope_path.clone())
                }
                TypeNamespaceItemKind::TypeAlias(scope_path) => {
                    ResolutionPos::Scope(scope_path.clone())
                }
                TypeNamespaceItemKind::EnumVariant(variant) => {
                    bail!(cannot_descend_into_enum_variant(ctx, variant.path()));
                }
                TypeNamespaceItemKind::PrimitiveType(type_) => {
                    if let Some(scope_path) = type_.type_scope_path() {
                        ResolutionPos::Scope(scope_path.clone())
                    } else {
                        ResolutionPos::Type(type_.clone())
                    }
                }
            },
            ResolvedPath::EnumVariant(variant) => {
                bail!(cannot_descend_into_enum_variant(ctx, &variant.path()));
            }
            ResolvedPath::ValueNamespaceItem(_)
            | ResolvedPath::MacroNamespaceItem(_)
            | ResolvedPath::Function(_)
            | ResolvedPath::ImplItem(_) => bail!(
                ErrorLevel::Detailed,
                "expected ResolvedPath::TypeNamespaceItem for all segments except the last one"
            ),
            ResolvedPath::Type(type_) => ResolutionPos::Type(type_.clone()),
            ResolvedPath::Trait(trait_) => ResolutionPos::Trait(trait_.clone()),
        };
        Ok(pos)
    }
}

fn cannot_descend_into_enum_variant(ctx: SegmentContext<'_>, path: &EnumVariantPath) -> Error {
    let Some(next_segment) = ctx.next_segment else {
        return Error::new_spanless(
            ErrorId::Internal,
            "missing next segment",
            ErrorLevel::Detailed,
        );
    };
    Error::new(
        ErrorId::DescendIntoEnumVariant,
        &next_segment.ident,
        format!(
            "cannot find `{}` in enum variant `{}`",
            next_segment.ident, path,
        ),
        "cannot descend into enum variant",
        ctx.error_level,
    )
}

/// Same as `ResolvedPath`, but excluding variants that cannot appear during import resolution.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[allow(
    clippy::enum_variant_names,
    reason = "just Type as variant name would be confusing because it's not just types"
)]
pub enum ResolvedImportPath {
    TypeNamespaceItem(TypeNamespaceItemKind),
    ValueNamespaceItem(ValueNamespaceItemKind),
    MacroNamespaceItem(MacroNamespaceItem),
}

/// Construct a trait instance from a trait type namespace item.
///
/// `self_type` is the type implementing the trait, as known from
/// qself part of the path or from surrounding context.
///
/// If `evaluate_default` is true, optional type parameters
/// will be set to their default value. Other parameters are set
/// to the trait's type parameters.
fn trait_to_instance(
    context: &InterpreterContext,
    trait_: TraitItem,
    self_type: &Type,
    evaluate_default: bool,
    error_level: ErrorLevel,
) -> Result<TraitInstance> {
    let mut arguments = Vec::new();
    let self_param = trait_
        .all_generics()
        .first()
        .context(error_level, "missing Self generic param for trait")?;

    // The mapping is used to replace references to `Self` and other type parameters
    // in the path with their actual values. For example, in `impl Add for i32`,
    // after inserting the default parameter value, we get `Add<Self>`,
    // and then it becomes `Add<i32>` due to this mapping being applied.
    //
    // After each type parameter becomes known, it's added to the mapping, so that
    // the following type parameters that use it would also be replaced.
    // For example:
    // ```
    // trait Tr<A = Self, B = (A, A)> {}
    // impl Tr for i32 {}
    // ```
    // In the impl block, `Tr` will become `Tr<i32, (i32, i32)>`.
    let mut mapping = IndexMap::new();
    mapping.insert(
        Type::GenericParameter(self_param.clone()),
        self_type.clone(),
    );

    for param in trait_.explicit_generics() {
        let arg = if evaluate_default && let Some(default) = param.default() {
            syn_type_to_type(
                context,
                &trait_.trait_path().clone().into(),
                default,
                PathContext::Regular,
                error_level,
            )?
            .substitute_params(context, &default.span(), &mapping, error_level)?
        } else {
            Type::GenericParameter(param.clone())
        };
        arguments.push(arg.clone());
        mapping.insert(Type::GenericParameter(param.clone()), arg);
    }

    Ok(TraitInstance::new(trait_, arguments))
}

fn ensure_no_leading_colon(
    path: &syn::Path,
    first_segment: &syn::PathSegment,
    error_level: ErrorLevel,
) -> Result<()> {
    if let Some(leading_colon) = &path.leading_colon {
        let span = leading_colon
            .span()
            .join(first_segment.ident.span())
            .unwrap_or_else(|| first_segment.ident.span().clone());
        bail!(Error::new(
            ErrorId::KeywordInGlobalPath,
            &span,
            format!("global paths cannot start with `{}`", first_segment.ident),
            "invalid path",
            error_level,
        ));
    }
    Ok(())
}

fn generics_not_allowed_err(
    segment: &syn::PathSegment,
    what: &str,
    error_level: ErrorLevel,
) -> Error {
    let args_text = match &segment.arguments {
        syn::PathArguments::None => {
            return Error::new_spanless(
                ErrorId::Internal,
                "unexpected empty path arguments",
                error_level,
            );
        }
        syn::PathArguments::AngleBracketed(args) => {
            let Some(arg) = args.args.first() else {
                return Error::new_spanless(
                    ErrorId::Internal,
                    "unexpected empty path arguments",
                    error_level,
                );
            };
            match arg {
                syn::GenericArgument::Lifetime(_) => "lifetime arguments",
                syn::GenericArgument::Type(_) | syn::GenericArgument::Constraint(_) => {
                    "type arguments"
                }
                syn::GenericArgument::Const(_) => "const arguments",
                syn::GenericArgument::AssocType(_) | syn::GenericArgument::AssocConst(_) => {
                    "associated item constraints"
                }
                _ => "generic arguments1",
            }
        }
        syn::PathArguments::Parenthesized(_) => "type arguments",
    };
    Error::new(
        ErrorId::GenericArgumentsNotAllowed,
        &segment.arguments,
        format!("{args_text} are not allowed on {what}"),
        "not allowed",
        error_level,
    )
}

fn ensure_keyword_is_first_segment(
    is_first_segment: bool,
    segment: &syn::PathSegment,
    error_level: ErrorLevel,
) -> Result<()> {
    if !is_first_segment {
        bail!(Error::new(
            ErrorId::KeywordNotAtStartOfPath,
            &segment.ident,
            format!(
                "`{}` in paths can only be used in start position",
                segment.ident
            ),
            "invalid path",
            error_level,
        ));
    }
    Ok(())
}

fn unresolved_name_error(pos: &ResolutionPos, ctx: SegmentContext<'_>) -> Error {
    Error::new(
        ErrorId::UnresolvedNameInPath,
        &ctx.segment.ident,
        if ctx.is_first_segment {
            format!("cannot find `{}` in current scope", ctx.segment.ident)
        } else {
            format!(
                "cannot find `{}` in {}",
                ctx.segment.ident,
                pos.description_for_error()
            )
        },
        "not found",
        ctx.error_level,
    )
}

/// Per-segment context.
#[derive(Clone, Copy)]
struct SegmentContext<'a> {
    interpreter: &'a InterpreterContext,
    path_context: PathContext,
    error_level: ErrorLevel,
    /// Scope that contains the original path (for visibility resolution
    /// and determining imported traits).
    original_scope_path: &'a ScopePath,
    /// `Self` type specifier of the qualified path.
    qself: Option<&'a syn::QSelf>,
    /// `Self` type specified for the qualified path.
    qself_type: Option<&'a Type>,
    /// The whole path being resolved (used for error reporting).
    path: &'a syn::Path,

    stage: ResolveStage,
    /// What kind of item is expected for the current segment.
    segment_namespace: NamespaceKind,
    /// The current segment.
    segment: &'a syn::PathSegment,
    is_first_segment: bool,
    is_last_segment: bool,
    next_segment: Option<&'a syn::PathSegment>,
}

impl<'a> SegmentContext<'a> {
    fn qself_span(&self) -> Span {
        if let Some(qself) = self.qself {
            let end_span = qself
                .position
                .checked_sub(1)
                .and_then(|i| self.path.segments.get(i))
                .map(|end| end.span())
                .unwrap_or_else(|| self.path.span());
            qself
                .span()
                .join(&end_span)
                .unwrap_or_else(|| qself.span().into_owned())
        } else {
            self.path.span().into_owned()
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

#[derive(Debug, Clone, Copy)]
enum LookupType {
    // Looking for items explicitly defined in the scope
    // or explicitly imported into the scope by name.
    Explicit,
    // Looking for items brought into scope by glob (`*`) imports.
    GlobImports,
    // Looking for item provided by the standard library prelude and
    // the language prelude.
    Preludes,
}

/// Construct a type from an enum type namespace item.
///
/// If `evaluate_default` is true, optional type parameters
/// will be set to their default value. Other parameters are set
/// to `Infer` (unknown type).
fn enum_to_type(
    ctx: &InterpreterContext,
    item: &EnumItem,
    evaluate_default: bool,
    error_level: ErrorLevel,
) -> Result<EnumType> {
    let mut arguments = Vec::new();
    for param in item.type_params() {
        let arg = if evaluate_default && let Some(default) = param.default() {
            syn_type_to_type(
                ctx,
                item.enum_scope_path(),
                default,
                PathContext::Regular,
                error_level,
            )?
        } else {
            Type::Infer
        };
        arguments.push(arg);
    }
    Ok(EnumType::new(item.enum_scope_path().clone(), arguments))
}

/// Construct a type from a struct type namespace item.
///
/// If `evaluate_default` is true, optional type parameters
/// will be set to their default value. Other parameters are set
/// to `Infer` (unknown type).
fn struct_to_type(
    ctx: &InterpreterContext,
    item: &StructItem,
    evaluate_default: bool,
    error_level: ErrorLevel,
) -> Result<StructType> {
    let mut arguments = Vec::new();
    for param in item.generics() {
        let arg = if evaluate_default && let Some(default) = param.default() {
            syn_type_to_type(
                ctx,
                item.struct_scope_path(),
                default,
                PathContext::Regular,
                error_level,
            )?
        } else {
            Type::Infer
        };
        arguments.push(arg);
    }
    Ok(StructType::new(item.struct_scope_path().clone(), arguments))
}

// Convert current position of path resolver from `ScopePath` to `Type`
// if possible.
fn scope_to_type(
    ctx: &InterpreterContext,
    scope_path: &ScopePath,
    error_level: ErrorLevel,
) -> Result<Option<Type>> {
    let Some((parent_path, ScopePathComponent::Type(ident))) = scope_path.split_last() else {
        return Ok(None);
    };
    let item = ctx
        .scopes
        .get(&parent_path)?
        .type_namespace
        .get(&ident)
        .context(error_level, "missing item")?;
    match &item.kind {
        TypeNamespaceItemKind::Enum(item) => Ok(Some(Type::Enum(enum_to_type(
            ctx,
            item,
            false,
            error_level,
        )?))),
        TypeNamespaceItemKind::Struct(item) => Ok(Some(Type::Struct(struct_to_type(
            ctx,
            item,
            false,
            error_level,
        )?))),
        TypeNamespaceItemKind::PrimitiveType(type_) => Ok(Some(type_.clone())),
        _ => Ok(None),
    }
}

// Convert current position of path resolver from `ScopePath` to `TraitInstance`
// if possible.
fn scope_to_trait(ctx: &SegmentContext, scope_path: &ScopePath) -> Result<Option<TraitInstance>> {
    let Some((parent_path, ScopePathComponent::Trait(ident))) = scope_path.split_last() else {
        return Ok(None);
    };
    let Some(self_type) = ctx.qself_type else {
        return Ok(None);
    };
    let item = ctx
        .interpreter
        .scopes
        .get(&parent_path)?
        .type_namespace
        .get(&ident)
        .context(ctx.error_level, "missing item")?
        .kind
        .as_trait()
        .context(ctx.error_level, "item is not trait")?;
    Ok(Some(trait_to_instance(
        ctx.interpreter,
        item.clone(),
        self_type,
        true,
        ctx.error_level,
    )?))
}

fn ensure_visible(
    ctx: SegmentContext<'_>,
    error_details: &mut Vec<ErrorDetail>,
    visibility: &Visibility,
    spanned: &impl Spanned,
    item_description: impl FnOnce() -> String,
) -> bool {
    let is_visible = visibility.is_visible_in(ctx.original_scope_path);
    if !is_visible && ctx.error_level == ErrorLevel::Detailed {
        error_details.push(ErrorDetail::new(
            ErrorId::UnresolvedName,
            spanned,
            format!(
                "{} is unavailable due to visibility specifier",
                item_description()
            ),
            None,
            ctx.error_level,
        ));
    }
    is_visible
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

// TODO: take `ResolvePathInnerArgs` (or a public equivalent) instead of 8 positional args.
#[allow(clippy::too_many_arguments)]
fn resolve_path(
    context: &InterpreterContext,
    original_scope_path: &ScopePath,
    qself: Option<&syn::QSelf>,
    path: &syn::Path,
    namespace: NamespaceKind,
    path_context: PathContext,
    error_level: ErrorLevel,
) -> Result<ResolvedPath> {
    match resolve_path_inner2(ResolvePathSingleStageArgs {
        context,
        original_scope_path,
        qself,
        path,
        namespace,
        path_context,
        error_level: ErrorLevel::Minimal,
    }) {
        Ok(value) => Ok(value),
        Err(err) => {
            if error_level == ErrorLevel::Minimal {
                // Nobody will look at this error, so skip the whole diagnostics pass.
                return Err(err);
            }
            match resolve_path_inner2(ResolvePathSingleStageArgs {
                context,
                original_scope_path,
                qself,
                path,
                namespace,
                path_context,
                error_level,
            }) {
                Ok(output) => bail!(
                    error_level,
                    "unexpected success on diagnostics run\n\
                        previously errored with: {err}\n\
                        new output: {output:?}"
                ),
                Err(err) => Err(err),
            }
        }
    }
}

fn resolve_path_inner2(mut args: ResolvePathSingleStageArgs<'_>) -> Result<ResolvedPath> {
    let result = resolve_path_single_stage(args.reborrow(), ResolveStage::Normal);

    if result.is_err()
        && args.qself.is_none()
        && use_lang_prelude_fallback(args.path, args.namespace)
    {
        return resolve_path_single_stage(args, ResolveStage::LangPreludeFallback);
    }

    result
}

/// Stage of path resolution. Every path resolution has two stages.
///
/// First, the normal stage runs, using the common resolution rules.
/// If it fails, lang prelude fallback stage runs. It tries to resolve
/// the path to an item in the [language prelude][1], ignoring other items that
/// may be shadowing it. For example, this works:
/// ```
/// mod f64 {
///     pub const X: u32 = 1;
/// }
///
/// fn main() {
///     println!("{}", f64::X); // 1
///     println!("{}", f64::MIN); // -17976931348623157000...000
///     let _y: f64 = 1.0;
/// }
/// ```
/// Even though `f64` module is clearly in scope and is shadowing `f64` primitive type in
/// the type namespace, the second path still resolves to associated constant `MIN`
/// of the primitive type, and `f64` resolves to the primitive type itself.
///
/// [1]: https://doc.rust-lang.org/reference/names/preludes.html#language-prelude
#[derive(Debug, Clone, Copy, PartialEq)]
enum ResolveStage {
    Normal,
    LangPreludeFallback,
}

#[derive(Debug)]
struct ResolvePathSingleStageArgs<'a> {
    context: &'a InterpreterContext,
    original_scope_path: &'a ScopePath,
    qself: Option<&'a syn::QSelf>,
    path: &'a syn::Path,
    namespace: NamespaceKind,
    path_context: PathContext,
    error_level: ErrorLevel,
}

impl<'a> ResolvePathSingleStageArgs<'a> {
    fn reborrow(&mut self) -> ResolvePathSingleStageArgs<'_> {
        ResolvePathSingleStageArgs {
            context: self.context,
            original_scope_path: self.original_scope_path,
            qself: self.qself,
            path: self.path,
            namespace: self.namespace,
            path_context: self.path_context,
            error_level: self.error_level,
        }
    }
}

/// Intermediate position during path resolution.
///
/// Each time a path segment is processed, the current position is modified,
/// and the next segment is looked up in the next position. For example, for
/// a path `crate::a::B`, `ResolutionPos` consequently changes to `crate`,
/// `crate::a`, and finally `crate::a::B`.
///
/// `ResolutionPos` typically holds a `ScopePath`. However, it can become a `Type` or
/// `TraitInstance` if `ScopePath` cannot sufficiently describe the position data.
/// For example, in a path `S::<u32>::m`, after the first segment is processed,
/// the resolution pos becomes the `S<u32>` type (or trait).
#[derive(Debug, Clone)]
enum ResolutionPos {
    Scope(ScopePath),
    Type(Type),
    Trait(TraitInstance),
}

impl ResolutionPos {
    fn description_for_error(&self) -> String {
        match self {
            ResolutionPos::Scope(scope_path) => format!("`{}`", scope_path),
            ResolutionPos::Type(type_) => type_.description_for_error(),
            ResolutionPos::Trait(trait_instance) => trait_instance.description_for_error(),
        }
    }

    fn scope_path(&self) -> Option<&ScopePath> {
        match self {
            ResolutionPos::Scope(scope_path) => Some(scope_path),
            // For enum variant resolution.
            ResolutionPos::Type(Type::Enum(type_)) => Some(type_.enum_scope_path()),
            _ => None,
        }
    }

    fn type_(&self, ctx: SegmentContext<'_>) -> Result<Option<Type>> {
        match self {
            ResolutionPos::Scope(scope_path) => {
                scope_to_type(ctx.interpreter, scope_path, ctx.error_level)
            }
            ResolutionPos::Type(type_) => Ok(Some(type_.clone())),
            ResolutionPos::Trait(_) => Ok(None),
        }
    }

    fn trait_(&self, ctx: SegmentContext<'_>) -> Result<Option<TraitInstance>> {
        match self {
            ResolutionPos::Scope(scope_path) => scope_to_trait(&ctx, scope_path),
            ResolutionPos::Trait(trait_) => Ok(Some(trait_.clone())),
            ResolutionPos::Type(_) => Ok(None),
        }
    }

    fn scope(&self) -> Option<&ScopePath> {
        if let Self::Scope(v) = self {
            Some(v)
        } else {
            None
        }
    }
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

/// Parse generic parameters of the current segment and output modified `ResolvedPath`.
fn apply_generic_arguments(
    ctx: &SegmentContext<'_>,
    resolved: ResolvedPath,
) -> Result<ResolvedPath> {
    let segment = ctx.segment;
    let error_level = ctx.error_level;

    if ctx.segment.ident == "Self" {
        bail!(Error::new(
            ErrorId::InvalidNumberOfGenericArguments,
            &ctx.segment.arguments,
            "type arguments are not allowed on `Self` constructor",
            "not allowed on `Self` constructor",
            error_level,
        ));
    }

    let output = match &resolved {
        ResolvedPath::TypeNamespaceItem(item) => match item {
            TypeNamespaceItemKind::Enum(item) => {
                let new_args = parse_generic_args(ctx, item.type_params())?;
                ResolvedPath::Type(Type::Enum(EnumType::new(
                    item.enum_scope_path().clone(),
                    new_args,
                )))
            }
            TypeNamespaceItemKind::EnumVariant(item) => {
                let arguments = parse_generic_args(ctx, item.enum_generics())?;
                let type_ = EnumType::new(item.path().enum_scope.clone(), arguments);
                ResolvedPath::EnumVariant(
                    type_
                        .enum_definition(ctx.interpreter, &ctx.path.span(), ctx.error_level)?
                        .variant(item.ident())?,
                )
            }
            TypeNamespaceItemKind::Struct(item) => {
                let new_args = parse_generic_args(ctx, item.generics())?;
                ResolvedPath::Type(Type::Struct(StructType::new(
                    item.struct_scope_path().clone(),
                    new_args,
                )))
            }
            TypeNamespaceItemKind::Union(_) => {
                bail!(unsupported(segment, "union generic arguments", error_level));
            }
            TypeNamespaceItemKind::ExternCrate(_)
            | TypeNamespaceItemKind::Module(_)
            | TypeNamespaceItemKind::PrimitiveType(_) => {
                return Err(generics_not_allowed_err(
                    ctx.segment,
                    &resolved.description_for_error(),
                    error_level,
                ));
            }
            TypeNamespaceItemKind::Trait(item) => {
                let arguments = parse_generic_args(ctx, item.explicit_generics())?;
                ResolvedPath::Trait(TraitInstance::new(item.clone(), arguments))
            }
            TypeNamespaceItemKind::TraitAlias(_) => {
                bail!(unsupported(
                    segment,
                    "trait alias generic arguments",
                    error_level
                ));
            }
            TypeNamespaceItemKind::TypeAlias(_scope_path) => {
                bail!(unsupported(
                    segment,
                    "type alias generic arguments",
                    error_level
                ));
            }
        },
        ResolvedPath::ValueNamespaceItem(item) => {
            let params = item.type_params(ctx.interpreter)?;
            let arguments = parse_generic_args(ctx, params.params())?;

            match item {
                ValueNamespaceItemKind::Function(item) => {
                    let mapping = params.create_mapping(&arguments)?;
                    ResolvedPath::Function(
                        item.definition(ctx.interpreter, error_level)?
                            .substitute_params(
                                ctx.interpreter,
                                &ctx.segment.arguments.span(),
                                &mapping,
                                error_level,
                            )?,
                    )
                }
                ValueNamespaceItemKind::Struct(item) => ResolvedPath::Type(Type::Struct(
                    StructType::new(item.struct_scope_path().clone(), arguments),
                )),
                ValueNamespaceItemKind::Variant(item) => {
                    let type_ = EnumType::new(item.path().enum_scope.clone(), arguments);
                    ResolvedPath::EnumVariant(
                        type_
                            .enum_definition(ctx.interpreter, &ctx.path.span(), ctx.error_level)?
                            .variant(item.ident())?,
                    )
                }
                ValueNamespaceItemKind::Const(_) | ValueNamespaceItemKind::Static(_) => {
                    // `parse_generic_args` can only succeed if no type params were supplied,
                    // so there is nothing to change.
                    resolved.clone()
                }
            }
        }
        ResolvedPath::ImplItem(item) => {
            let params = item
                .type_params()
                .map(|params| params.params())
                .unwrap_or_default();
            let arguments = parse_generic_args(ctx, params)?;

            match item {
                ImplItemDefinition::Method(method) => {
                    let mapping = method.as_function().generics().create_mapping(&arguments)?;
                    let new_method = method.substitute_params(
                        ctx.interpreter,
                        &ctx.segment.arguments.span(),
                        &mapping,
                        error_level,
                    )?;
                    ResolvedPath::ImplItem(ImplItemDefinition::Method(new_method))
                }
                ImplItemDefinition::Const(_) => {
                    // `parse_generic_args` can only succeed if no type params were supplied,
                    // so there is nothing to change.
                    resolved.clone()
                }
                ImplItemDefinition::Type(type_) => {
                    let mapping = type_.type_params().create_mapping(&arguments)?;
                    let new_type = type_.substitute_params(
                        ctx.interpreter,
                        &ctx.segment.arguments.span(),
                        &mapping,
                        error_level,
                    )?;
                    ResolvedPath::ImplItem(ImplItemDefinition::Type(new_type))
                }
            }
        }
        ResolvedPath::MacroNamespaceItem(_) => {
            bail!(unsupported(segment, "macro generic arguments", error_level));
        }
        ResolvedPath::Type(_) | ResolvedPath::Trait(_) | ResolvedPath::EnumVariant(_) => {
            bail!(
                ErrorLevel::Detailed,
                "unexpected generic arguments on {resolved:?}"
            )
        }
        ResolvedPath::Function(_) => bail!(
            ErrorLevel::Detailed,
            "unexpected generic arguments on {resolved:?} (already applied arguments)"
        ),
    };
    Ok(output)
}

/// Perform the requested `stage` of path resolution.
fn resolve_path_single_stage(
    args: ResolvePathSingleStageArgs,
    stage: ResolveStage,
) -> Result<ResolvedPath> {
    let ResolvePathSingleStageArgs {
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
            args.path_context,
            error_level,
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
                args.path_context,
                error_level,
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
        let segment_namespace = if !is_last_segment || namespace == NamespaceKind::Type {
            NamespaceKind::Type
        } else {
            namespace
        };
        let next_segment = path.segments.get(segment_index + 1);
        let ctx = SegmentContext {
            interpreter: context,
            error_level,
            path_context,
            path,
            original_scope_path,
            segment_namespace,
            segment,
            is_first_segment,
            is_last_segment,
            stage,
            qself,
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

fn parse_generic_args(ctx: &SegmentContext, item_generics: &[TypeParameter]) -> Result<Vec<Type>> {
    let error_level = ctx.error_level;
    let arguments = match &ctx.segment.arguments {
        syn::PathArguments::None => bail!(ctx.error_level, "unexpected empty generics"),
        syn::PathArguments::AngleBracketed(arguments) => arguments,
        syn::PathArguments::Parenthesized(_) => {
            bail!(ctx.error_level, "unexpected parenthesized generics")
        }
    };
    let mut type_arguments = Vec::new();
    for argument in &arguments.args {
        match argument {
            syn::GenericArgument::Type(type_) => type_arguments.push(type_),
            // Ignore unsupported args for now.
            syn::GenericArgument::Lifetime(_)
            | syn::GenericArgument::Const(_)
            | syn::GenericArgument::AssocType(_)
            | syn::GenericArgument::AssocConst(_)
            | syn::GenericArgument::Constraint(_) => {}
            _ => {}
        }
    }
    let min_generics = item_generics
        .iter()
        .filter(|t| t.default().is_none())
        .count();
    let max_generics = item_generics.len();
    if type_arguments.len() < min_generics || type_arguments.len() > max_generics {
        bail!(Error::new(
            ErrorId::InvalidNumberOfGenericArguments,
            arguments,
            format!(
                "expected {} type arguments, provided {}",
                if min_generics == max_generics {
                    format!("{min_generics}")
                } else {
                    format!("from {min_generics} to {max_generics}")
                },
                type_arguments.len()
            ),
            "invalid number of generic arguments",
            error_level,
        ));
    }
    let mut new_types = Vec::new();
    for zipped in type_arguments.iter().zip_longest(item_generics) {
        let param_value = match zipped {
            EitherOrBoth::Both(arg, _) | EitherOrBoth::Left(arg) => syn_type_to_type(
                ctx.interpreter,
                ctx.original_scope_path,
                arg,
                ctx.path_context,
                error_level,
            )?,
            EitherOrBoth::Right(param) => syn_type_to_type(
                ctx.interpreter,
                param.declaration_scope_path(),
                param
                    .default()
                    .context(ErrorLevel::Detailed, "missing expected default")?,
                ctx.path_context,
                error_level,
            )?,
        };

        new_types.push(param_value);
    }
    Ok(new_types)
}
