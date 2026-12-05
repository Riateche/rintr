use {
    crate::{
        bail,
        definitions::{
            ConstDefinition, ConstParameter, ConstParameterValue, EnumVariantDefinition,
            FunctionDefinition, ImplItemDefinition, Knowns, Parameter, Parameters,
            StaticDefinition, StructDefinition, StructVariantOrUnionDefinition,
            SubstitutionContext, TraitInstance,
        },
        error::{ErrorId, ErrorLevel, Result, WithErrSpan},
        namespace::{
            MacroNamespaceItem, NamespaceKind, TypeNamespaceItemKind, ValueNamespaceItemKind,
        },
        packages::{Definitions, ItemGraph, ResolverEnv},
        path_resolver::{
            PathContext,
            errors::expected_x_got_y_error,
            generics::{
                TraitBound, struct_to_type, trait_alias_to_traits, trait_to_instance,
                type_alias_to_type, union_to_type,
            },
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

/// The generic parameters that a segment of a path in a type gives arguments for.
pub struct SegmentGenerics {
    pub lifetime_count: usize,
    /// The type and const parameters. An implicit `Self` is left out.
    pub params: Vec<Parameter>,
}

#[derive(Debug, Clone, Copy)]
pub struct ResolutionContext<'a> {
    pub definitions: Definitions<'a>,
    /// Scope that contains the path being resolved.
    pub scope_path: &'a ScopePath,
    /// Bounds in effect where the path is written.
    pub knowns: &'a Knowns,
    pub error_level: ErrorLevel,
}

impl<'a> ResolutionContext<'a> {
    fn args<'s>(
        self,
        qself: Option<&'s syn::QSelf>,
        path: &'s syn::Path,
        namespace: NamespaceKind,
        path_context: PathContext,
        unknown_factory: Option<&'s mut UnknownFactory>,
    ) -> ResolvePathArgs<'s>
    where
        'a: 's,
    {
        ResolvePathArgs {
            context: self.definitions.into(),
            original_scope_path: self.scope_path,
            qself,
            path,
            namespace,
            path_context,
            knowns: self.knowns,
            unknown_factory,
            error_level: self.error_level,
        }
    }

    /// The generic parameters of what the segment at `index` of `path` names, leaving its
    /// own generic arguments unread. `None` if that is nothing that takes generic
    /// arguments in a type: a module, a type parameter, `Self`.
    pub fn segment_generics(
        self,
        qself: Option<&syn::QSelf>,
        path: &syn::Path,
        index: usize,
    ) -> Result<Option<SegmentGenerics>> {
        let mut prefix = syn::Path {
            leading_colon: path.leading_colon.clone(),
            segments: path.segments.iter().take(index + 1).cloned().collect(),
        };
        if let Some(last) = prefix.segments.last_mut() {
            last.arguments = syn::PathArguments::None;
        }
        // The segments before the position of a qualified path's type are the trait it is
        // seen as, and resolve on their own.
        let qself = qself.filter(|qself| index >= qself.position);
        let resolved = resolve_path(&mut self.args(
            qself,
            &prefix,
            NamespaceKind::Type,
            PathContext::Regular,
            None,
        ))?;
        let generics = |lifetime_count: usize, params: &[Parameter]| {
            Some(SegmentGenerics {
                lifetime_count,
                params: params.to_vec(),
            })
        };
        Ok(match resolved {
            ResolvedPath::TypeNamespaceItem(item) => match item {
                TypeNamespaceItemKind::Enum(item) => {
                    generics(item.lifetime_params().len(), item.params())
                }
                TypeNamespaceItemKind::Struct(item) => {
                    generics(item.lifetime_params().len(), item.params())
                }
                TypeNamespaceItemKind::Union(item) => {
                    generics(item.lifetime_params().len(), item.params())
                }
                TypeNamespaceItemKind::Trait(item) => {
                    generics(item.lifetime_params().len(), item.explicit_params())
                }
                TypeNamespaceItemKind::TraitAlias(item) => {
                    generics(item.lifetime_params().len(), item.explicit_params())
                }
                TypeNamespaceItemKind::TypeAlias(item) => {
                    generics(item.lifetime_params().len(), item.params())
                }
                TypeNamespaceItemKind::EnumVariant(_)
                | TypeNamespaceItemKind::ExternCrate(_)
                | TypeNamespaceItemKind::Module(_)
                | TypeNamespaceItemKind::PrimitiveType(_) => None,
            },
            ResolvedPath::ImplItem(ImplItemDefinition::Type(item)) => {
                generics(0, item.params().params())
            }
            _ => None,
        })
    }

    /// Convert `syn::Path` (optionally with `syn::QSelf`) to `Type`.
    ///
    /// Path is resolved relative to `self.scope_path`.
    pub fn resolve_path_as_type(
        self,
        qself: Option<&syn::QSelf>,
        path: &syn::Path,
        path_context: PathContext,
        unknown_factory: Option<&mut UnknownFactory>,
    ) -> Result<Type> {
        let error_level = self.error_level;
        let mut args = self.args(
            qself,
            path,
            NamespaceKind::Type,
            path_context,
            unknown_factory,
        );
        // Try with cheap errors first, then retry with detailed errors if requested.
        args.error_level = ErrorLevel::Minimal;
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

    /// Convert `syn::Path` to an item that can appear in a struct constructor or struct pattern.
    ///
    /// Path is resolved relative to `self.scope_path`.
    pub fn resolve_path_as_struct_variant_or_union(
        self,
        qself: Option<&syn::QSelf>,
        path: &syn::Path,
        path_context: PathContext,
        unknown_factory: &mut UnknownFactory,
    ) -> Result<StructVariantOrUnionDefinition> {
        let context = self.definitions;
        let knowns = self.knowns;
        let error_level = self.error_level;
        let resolved = resolve_path(&mut self.args(
            qself,
            path,
            NamespaceKind::Type,
            path_context,
            Some(unknown_factory),
        ))?;
        match &resolved {
            ResolvedPath::TypeNamespaceItem(resolved) => match resolved {
                TypeNamespaceItemKind::Struct(item) => Ok(StructVariantOrUnionDefinition::Struct(
                    struct_to_type(
                        context,
                        item,
                        false,
                        knowns,
                        Some(unknown_factory),
                        error_level,
                    )
                    .or_err_span(path)?
                    .struct_definition(context, knowns, error_level)
                    .or_err_span(&path.span())?,
                )),
                TypeNamespaceItemKind::Union(item) => Ok(StructVariantOrUnionDefinition::Union(
                    union_to_type(
                        context,
                        item,
                        false,
                        knowns,
                        Some(unknown_factory),
                        error_level,
                    )
                    .or_err_span(path)?
                    .union_definition(context, knowns, error_level)
                    .or_err_span(&path.span())?,
                )),
                TypeNamespaceItemKind::EnumVariant(item) => {
                    let enum_item = context.item_graph.enum_item(&item.path().enum_scope)?;
                    Ok(StructVariantOrUnionDefinition::Variant(
                        enum_item
                            .definition(context, error_level)?
                            .variant(item.ident())?,
                    ))
                }
                TypeNamespaceItemKind::TypeAlias(item) => {
                    let type_ = type_alias_to_type(
                        context,
                        item,
                        true,
                        knowns,
                        Some(unknown_factory),
                        error_level,
                    )
                    .or_err_span(&path.span())?;
                    match type_ {
                        Type::Struct(struct_type) => Ok(StructVariantOrUnionDefinition::Struct(
                            struct_type
                                .struct_definition(context, knowns, error_level)
                                .or_err_span(&path.span())?,
                        )),
                        Type::Union(union_type) => Ok(StructVariantOrUnionDefinition::Union(
                            union_type
                                .union_definition(context, knowns, error_level)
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
                Type::Union(union_type) => Ok(StructVariantOrUnionDefinition::Union(
                    union_type
                        .union_definition(context, knowns, error_level)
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
    /// Trait aliases are rejected: they are only allowed in a bound or in a trait object
    /// type, because an alias may stand for a combination of several traits, and every
    /// other context (e.g. `impl Trait for Type` or a qualified path) needs exactly one.
    /// Use [`Self::resolve_path_as_trait_bound`] where they are allowed.
    ///
    /// Path is resolved relative to `self.scope_path`.
    pub fn resolve_path_as_trait(
        self,
        path: &syn::Path,
        self_type: &Type,
        path_context: PathContext,
        unknown_factory: Option<&mut UnknownFactory>,
    ) -> Result<TraitInstance> {
        let context = self.definitions;
        let knowns = self.knowns;
        let error_level = self.error_level;
        let resolved = resolve_path(&mut self.args(
            None,
            path,
            NamespaceKind::Type,
            path_context,
            unknown_factory,
        ))?;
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
            ResolvedPath::Trait(instance) => {
                instance.with_self_type(context, self_type, knowns, error_level)
            }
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

    /// Convert `syn::Path` written in bound position to the traits it requires.
    ///
    /// If `path` refers to a trait, it returns a single trait instance.
    /// If it uses a trait alias, it can resolve to a combination of multiple trait instances,
    /// along with the associated types the alias gives a value to.
    ///
    /// Path is resolved relative to `self.scope_path`.
    pub fn resolve_path_as_trait_bound(
        self,
        path: &syn::Path,
        self_type: &Type,
        path_context: PathContext,
        unknown_factory: Option<&mut UnknownFactory>,
    ) -> Result<TraitBound> {
        let context = self.definitions;
        let knowns = self.knowns;
        let error_level = self.error_level;
        let mut args = self.args(
            None,
            path,
            NamespaceKind::Type,
            path_context,
            unknown_factory,
        );
        let resolved = resolve_path(&mut args)?;
        match resolved {
            ResolvedPath::TypeNamespaceItem(resolved) => match resolved {
                TypeNamespaceItemKind::Trait(item) => Ok(TraitBound {
                    traits: vec![trait_to_instance(
                        context,
                        item,
                        self_type,
                        true,
                        knowns,
                        error_level,
                    )?],
                    bindings: Vec::new(),
                }),
                TypeNamespaceItemKind::TraitAlias(item) => trait_alias_to_traits(
                    context,
                    &item,
                    self_type,
                    true,
                    knowns,
                    args.unknown_factory.as_deref_mut(),
                    error_level,
                ),
                _ => Err(expected_x_got_y_error(
                    ErrorId::ExpectedTrait,
                    "trait",
                    &resolved.description_for_error(),
                    path,
                    error_level,
                )),
            },
            ResolvedPath::Trait(instance) => Ok(TraitBound {
                traits: vec![instance.with_self_type(context, self_type, knowns, error_level)?],
                bindings: Vec::new(),
            }),
            ResolvedPath::ValueNamespaceItem(_)
            | ResolvedPath::MacroNamespaceItem(_)
            | ResolvedPath::Type(_)
            | ResolvedPath::EnumVariant(_)
            | ResolvedPath::Function(_)
            | ResolvedPath::ImplItem(_)
            | ResolvedPath::ConstParameter(_) => {
                bail!(
                    error_level,
                    "requested resolve path as trait bound, got {resolved:?}"
                );
            }
        }
    }

    /// Convert `syn::Path` to an item that can be used in value position.
    ///
    /// Path is resolved relative to `self.scope_path`.
    pub fn resolve_path_as_value_definition(
        self,
        qself: Option<&syn::QSelf>,
        path: &syn::Path,
        unknown_factory: &mut UnknownFactory,
    ) -> Result<ValueDefinition> {
        let context = self.definitions;
        let knowns = self.knowns;
        let error_level = self.error_level;
        let resolved = resolve_path(&mut self.args(
            qself,
            path,
            NamespaceKind::Value,
            PathContext::Regular,
            Some(unknown_factory),
        ))?;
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
                ValueNamespaceItemKind::Static(item) => {
                    Ok(item.definition(context, error_level)?.into())
                }
            },
            ResolvedPath::ImplItem(item) => match item {
                ImplItemDefinition::Method(definition) => {
                    Ok(definition.as_function().clone().into())
                }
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

#[derive(Debug, Clone, PartialEq, From)]
pub enum ValueDefinition {
    Function(FunctionDefinition),
    Struct(StructDefinition),
    Variant(EnumVariantDefinition),
    Const(ConstDefinition),
    Static(StaticDefinition),
    ConstParameter(ConstParameter),
}

impl ValueDefinition {
    pub fn params(&self) -> Option<&Parameters> {
        match self {
            ValueDefinition::Function(definition) => Some(definition.params()),
            ValueDefinition::Struct(definition) => Some(definition.params()),
            ValueDefinition::Variant(definition) => Some(definition.enum_().params()),
            ValueDefinition::Const(_)
            | ValueDefinition::Static(_)
            | ValueDefinition::ConstParameter(_) => None,
        }
    }

    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        let output = match self {
            ValueDefinition::Function(definition) => definition.substitute_params(context)?.into(),
            ValueDefinition::Struct(definition) => definition.substitute_params(context)?.into(),
            ValueDefinition::Variant(definition) => definition.substitute_params(context)?.into(),
            ValueDefinition::Const(definition) => definition.substitute_params(context)?.into(),
            // A static is never generic.
            ValueDefinition::Static(definition) => definition.clone().into(),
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
            | Type::Union(..)
            | Type::Fn(..)
            | Type::Ref(_)
            | Type::Pointer(_)
            | Type::Parameter(..)
            | Type::AssociatedType(_)
            | Type::Unknown(_)
            | Type::Closure(_)
            | Type::Dyn(_)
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
