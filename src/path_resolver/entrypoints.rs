use {
    crate::{
        bail,
        definitions::{
            ConstDefinition, ConstParameter, ConstParameterValue, EnumVariantDefinition,
            FunctionDefinition, ImplItemDefinition, Knowns, Parameters, StructDefinition,
            StructVariantOrUnionDefinition, SubstitutionContext, TraitInstance,
        },
        error::{ErrorId, ErrorLevel, Result, WithErrSpan, unsupported},
        namespace::{
            MacroNamespaceItem, NamespaceKind, TypeNamespaceItemKind, ValueNamespaceItemKind,
        },
        packages::{Definitions, ItemGraph, ResolverEnv},
        path_resolver::{
            PathContext,
            errors::expected_x_got_y_error,
            generics::{struct_to_type, trait_to_instance, type_alias_to_type},
            resolve_path, resolve_path_as_type_both_stages,
            types::{ResolvePathArgs, ResolvedPath},
        },
        scope_path::ScopePath,
        type_::Type,
        type_check::UnknownFactory,
    },
    derive_more::From,
    serde::{Deserialize, Serialize},
    syn::spanned::Spanned,
};

/// Convert `syn::Path` (optionally with `syn::QSelf`) to `Type`.
///
/// Path is resolved relative to `original_scope_path`.
pub fn resolve_path_as_type(
    context: Definitions<'_>,
    original_scope_path: &ScopePath,
    qself: Option<&syn::QSelf>,
    path: &syn::Path,
    path_context: PathContext,
    knowns: &Knowns,
    unknown_factory: Option<&mut UnknownFactory>,
    error_level: ErrorLevel,
) -> Result<Type> {
    let mut args = ResolvePathArgs {
        context: context.into(),
        original_scope_path,
        qself,
        path,
        path_context,
        namespace: NamespaceKind::Type,
        knowns,
        unknown_factory,
        error_level: ErrorLevel::Minimal,
    };
    match resolve_path_as_type_both_stages(&mut args) {
        Ok(value) => Ok(value),
        Err(err) => {
            // Fetch detailed error if requested.
            if error_level == ErrorLevel::Minimal {
                return Err(err);
            }
            args.error_level = error_level;
            match resolve_path_as_type_both_stages(&mut args) {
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

/// Convert `syn::Path` to a module scope path.
///
/// Path is resolved relative to `original_scope_path`.
pub fn resolve_path_as_module(
    context: ResolverEnv<'_>,
    original_scope_path: &ScopePath,
    path: &syn::Path,
    path_context: PathContext,
    error_level: ErrorLevel,
) -> Result<ScopePath> {
    let resolved = resolve_path(&mut ResolvePathArgs {
        context,
        original_scope_path,
        qself: None,
        path,
        namespace: NamespaceKind::Type,
        path_context,
        // A module path is always written in module scope, where no bounds are in effect.
        knowns: &Knowns::EMPTY,
        unknown_factory: None,
        error_level,
    })?;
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
        | ResolvedPath::ImplItem(_)
        | ResolvedPath::ConstParameter(_) => {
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
    context: Definitions<'_>,
    original_scope_path: &ScopePath,
    qself: Option<&syn::QSelf>,
    path: &syn::Path,
    path_context: PathContext,
    knowns: &Knowns,
    unknown_factory: &mut UnknownFactory,
    error_level: ErrorLevel,
) -> Result<StructVariantOrUnionDefinition> {
    let resolved = resolve_path(&mut ResolvePathArgs {
        context: context.into(),
        original_scope_path,
        qself,
        path,
        namespace: NamespaceKind::Type,
        path_context,
        knowns,
        unknown_factory: Some(unknown_factory),
        error_level,
    })?;
    match &resolved {
        ResolvedPath::TypeNamespaceItem(resolved) => match resolved {
            TypeNamespaceItemKind::Struct(item) => Ok(StructVariantOrUnionDefinition::Struct(
                struct_to_type(context, item, false, knowns, error_level)?
                    .struct_definition(context, knowns, error_level)
                    .or_err_span(&path.span())?,
            )),
            TypeNamespaceItemKind::EnumVariant(item) => {
                let enum_item = context.scopes.enum_item(&item.path().enum_scope)?;
                Ok(StructVariantOrUnionDefinition::Variant(
                    enum_item
                        .definition(context, error_level)?
                        .variant(item.ident())?,
                ))
            }
            TypeNamespaceItemKind::TypeAlias(item) => {
                let type_ = type_alias_to_type(context, item, true, knowns, error_level)
                    .or_err_span(&path.span())?;
                match type_ {
                    Type::Struct(struct_type) => Ok(StructVariantOrUnionDefinition::Struct(
                        struct_type
                            .struct_definition(context, knowns, error_level)
                            .or_err_span(&path.span())?,
                    )),
                    _ => Err(expected_x_got_y_error(
                        ErrorId::ExpectedStructVariantOrUnion,
                        "struct, variant or union",
                        &resolved.description_for_error(),
                        path,
                        error_level,
                    )),
                }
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
                struct_type
                    .struct_definition(context, knowns, error_level)
                    .or_err_span(&path.span())?,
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
        | ResolvedPath::ImplItem(_)
        | ResolvedPath::ConstParameter(_) => {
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
    context: Definitions<'_>,
    original_scope_path: &ScopePath,
    path: &syn::Path,
    self_type: &Type,
    path_context: PathContext,
    knowns: &Knowns,
    unknown_factory: Option<&mut UnknownFactory>,
    error_level: ErrorLevel,
) -> Result<TraitInstance> {
    let resolved = resolve_path(&mut ResolvePathArgs {
        context: context.into(),
        original_scope_path,
        qself: None,
        path,
        namespace: NamespaceKind::Type,
        path_context,
        knowns,
        unknown_factory,
        error_level,
    })?;
    match resolved {
        ResolvedPath::TypeNamespaceItem(resolved) => match resolved {
            TypeNamespaceItemKind::Trait(item) => {
                trait_to_instance(context, item, self_type, true, knowns, error_level)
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
        | ResolvedPath::ImplItem(_)
        | ResolvedPath::ConstParameter(_) => {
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
    ConstParameter(ConstParameter),
}

impl ValueDefinition {
    pub fn params(&self) -> Option<&Parameters> {
        match self {
            ValueDefinition::Function(definition) => Some(definition.params()),
            ValueDefinition::Struct(definition) => Some(definition.params()),
            ValueDefinition::Variant(definition) => Some(definition.enum_().params()),
            ValueDefinition::Const(_) | ValueDefinition::ConstParameter(_) => None,
        }
    }

    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        let output = match self {
            ValueDefinition::Function(definition) => definition.substitute_params(context)?.into(),
            ValueDefinition::Struct(definition) => definition.substitute_params(context)?.into(),
            ValueDefinition::Variant(definition) => definition.substitute_params(context)?.into(),
            ValueDefinition::Const(definition) => definition.substitute_params(context)?.into(),
            ValueDefinition::ConstParameter(param) => {
                if let Some(mapped) = context
                    .mapping
                    .consts()
                    .get(&ConstParameterValue::Param(param.clone()))
                {
                    match mapped {
                        ConstParameterValue::Param(param) => {
                            ValueDefinition::ConstParameter(param.clone())
                        }
                        _ => bail!(
                            context.error_level,
                            "cannot represent {mapped:?} as ValueDefinition"
                        ),
                    }
                } else {
                    ValueDefinition::ConstParameter(param.clone())
                }
            }
        };
        Ok(output)
    }
}

/// Convert `syn::Path` to an item that can be used in value position.
///
/// Path is resolved relative to `original_scope_path`.
pub fn resolve_path_as_value_definition(
    context: Definitions<'_>,
    original_scope_path: &ScopePath,
    qself: Option<&syn::QSelf>,
    path: &syn::Path,
    knowns: &Knowns,
    unknown_factory: &mut UnknownFactory,
    error_level: ErrorLevel,
) -> Result<ValueDefinition> {
    let resolved = resolve_path(&mut ResolvePathArgs {
        context: context.into(),
        original_scope_path,
        qself,
        path,
        namespace: NamespaceKind::Value,
        path_context: PathContext::Regular,
        knowns,
        unknown_factory: Some(unknown_factory),
        error_level,
    })?;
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
                .struct_definition(context, knowns, error_level)
                .or_err_span(&path.span())?
                .into()),
            _ => bail!(
                error_level,
                "requested resolve path as value, got {type_:?}"
            ),
        },
        ResolvedPath::EnumVariant(variant) => Ok(variant.into()),
        ResolvedPath::ConstParameter(value) => Ok(value.into()),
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

pub fn resolve_path_as_import(
    context: ItemGraph<'_>,
    original_scope_path: &ScopePath,
    path: &syn::Path,
    namespace: NamespaceKind,
    error_level: ErrorLevel,
) -> Result<ResolvedImportPath> {
    let resolved = resolve_path(&mut ResolvePathArgs {
        context: context.into(),
        original_scope_path,
        qself: None,
        path,
        namespace,
        path_context: PathContext::Import,
        // An import path is always written in module scope, where no bounds are in effect.
        knowns: &Knowns::EMPTY,
        unknown_factory: None,
        error_level,
    })?;
    match resolved {
        ResolvedPath::TypeNamespaceItem(item) => Ok(ResolvedImportPath::TypeNamespaceItem(item)),
        ResolvedPath::ValueNamespaceItem(item) => Ok(ResolvedImportPath::ValueNamespaceItem(item)),
        ResolvedPath::MacroNamespaceItem(item) => Ok(ResolvedImportPath::MacroNamespaceItem(item)),
        ResolvedPath::Type(type_) => match type_ {
            Type::Numeric(_) | Type::Str | Type::Never => Ok(
                ResolvedImportPath::TypeNamespaceItem(TypeNamespaceItemKind::PrimitiveType(type_)),
            ),
            Type::Slice(_)
            | Type::Array(_)
            | Type::Tuple(_)
            | Type::Enum(..)
            | Type::Struct(..)
            | Type::Fn(..)
            | Type::Ref(_)
            | Type::Pointer(_)
            | Type::Parameter(..)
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
        | ResolvedPath::Function(_)
        | ResolvedPath::ConstParameter(_) => {
            bail!(
                error_level,
                "requested resolve path as import, got {resolved:?}"
            );
        }
    }
}
