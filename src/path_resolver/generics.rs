use {
    crate::{
        bail,
        definitions::{
            Bound, Bounds, ConstParameterValue, EnumItem, ImplItemDefinition, Knowns, ParamMapping,
            Parameter, ParameterValue, StructItem, SubstitutionContext, TraitAliasItem,
            TraitInstance, TraitItem, TypeAliasItem, UnionItem, evaluate_const_param_expr,
            evaluate_const_param_expr_from_syn_type,
        },
        error::{Context, Error, ErrorId, ErrorLevel, Result, WithErrSpan, unsupported},
        namespace::{TypeNamespaceItemKind, ValueNamespaceItemKind},
        packages::Definitions,
        path_resolver::{
            PathContext, ResolutionContext,
            errors::generics_not_allowed_err,
            types::{ResolvedPath, SegmentContext},
        },
        scope_path::{ScopePath, ScopePathComponent},
        type_::{
            EnumType, Region, StructType, TupleType, Type, UnionType, resolve_lifetime,
            syn_type_to_type,
        },
        type_check::UnknownFactory,
        well_known::WELL_KNOWN,
    },
    itertools::{EitherOrBoth, Itertools},
    syn::spanned::Spanned,
};

/// Evaluate the generic arguments written on the current segment against `item_params`.
///
/// `trait_` is the trait the segment resolved to (if any). Parenthesized arguments
/// are sugar for the `Fn` family, and only the resolved trait can say whether this is one of
/// them -- the name at the use site may be an alias or a trait of the user's own.
///
/// `lifetime_count` is as in [`parse_param_values`].
pub fn parse_params(
    ctx: &mut SegmentContext,
    item_params: &[Parameter],
    lifetime_count: Option<usize>,
    trait_: Option<&TraitItem>,
) -> Result<GenericArguments> {
    match &ctx.segment.arguments {
        syn::PathArguments::None => bail!(Error::new(
            ErrorId::Internal,
            &ctx.segment.ident,
            "unexpected empty generics",
            "no generic arguments here",
            ctx.error_level,
        )),
        syn::PathArguments::AngleBracketed(arguments) => parse_param_values(
            ResolutionContext {
                definitions: ctx
                    .interpreter
                    .require_definitions(ctx.path, ctx.error_level)?,
                scope_path: ctx.original_scope_path,
                knowns: ctx.knowns,
                error_level: ctx.error_level,
            },
            ctx.path_context,
            ctx.unknown_factory.as_deref_mut(),
            item_params,
            lifetime_count,
            arguments,
        ),
        syn::PathArguments::Parenthesized(arguments) => {
            // `Trait(A, B) -> R` is sugar for the `Fn` family only, and accepting it for
            // anything else would silently turn its arguments into one tuple parameter.
            if !trait_.is_some_and(|trait_| {
                WELL_KNOWN
                    .traits
                    .all_fn_traits
                    .contains(trait_.trait_path())
            }) {
                bail!(unsupported(
                    &ctx.segment,
                    "parenthesized arguments for anything but an `Fn` trait",
                    ctx.error_level,
                ));
            }
            let mut parsed_arguments = Vec::new();
            for argument in &arguments.inputs {
                parsed_arguments.push(syn_type_to_type(
                    ctx.interpreter
                        .require_definitions(ctx.path, ctx.error_level)?,
                    ctx.original_scope_path,
                    &argument.ty,
                    ctx.path_context,
                    ctx.knowns,
                    ctx.unknown_factory.as_deref_mut(),
                    ctx.error_level,
                )?);
            }
            // Note: return type bound is handled separately in `parse_associated_type_bindings`.
            Ok(GenericArguments {
                values: vec![ParameterValue::Type(
                    TupleType::new(parsed_arguments).into(),
                )],
                regions: vec![Region::Erased; lifetime_count.unwrap_or(0)],
            })
        }
    }
}

/// The generic arguments of an item, as [`parse_param_values`] reads them.
pub struct GenericArguments {
    /// One value per declared type or const parameter.
    pub values: Vec<ParameterValue>,
    /// The lifetime arguments. One per lifetime parameter if their number was given, and
    /// the ones that were written otherwise.
    pub regions: Vec<Region>,
}

fn lifetime_parameter_count(definitions: Definitions<'_>, item_scope_path: &ScopePath) -> usize {
    definitions
        .item_graph
        .scope(item_scope_path)
        .map_or(0, |scope| scope.lifetime_params.len())
}

/// The lifetime arguments of a struct, enum or union that is named without any.
fn erased_regions(definitions: Definitions<'_>, item_scope_path: &ScopePath) -> Vec<Region> {
    vec![Region::Erased; lifetime_parameter_count(definitions, item_scope_path)]
}

/// Evaluate an explicit generic argument list against a declaration's parameters.
///
/// Arguments are matched positionally: a slot declared `const` evaluates its argument as a
/// const value, every other slot as a type. Parameters left unprovided fall back to their
/// defaults, so the result always has one value per declared parameter.
///
/// `lifetime_count` is the number of lifetime parameters of the declaration, if it is a
/// struct, an enum or a union: the lifetime arguments are either all written or all left
/// out, and ones left out are erased. With `None` the lifetime arguments only have to name
/// something.
pub fn parse_param_values(
    context: ResolutionContext<'_>,
    path_context: PathContext,
    mut unknown_factory: Option<&mut UnknownFactory>,
    item_params: &[Parameter],
    lifetime_count: Option<usize>,
    arguments: &syn::AngleBracketedGenericArguments,
) -> Result<GenericArguments> {
    let mut params = Vec::<ParameterValue>::new();
    let mut regions = Vec::<Region>::new();
    for argument in &arguments.args {
        // `None` once the arguments outrun the declaration: the arity check below reports
        // that, so don't mistake it for a slot that expects a type.
        let expected_param = item_params.get(params.len());
        let expected_const_type = expected_param
            .and_then(|p| p.as_const())
            .map(|c| c.parse_type(context.definitions, context.knowns, context.error_level))
            .transpose()?;
        match argument {
            syn::GenericArgument::Type(type_) => {
                let param = if let (Some(_), syn::Type::Infer(_), Some(unknown_factory)) =
                    (&expected_const_type, type_, unknown_factory.as_deref_mut())
                {
                    // `S<_>` in a body: the value is for inference to find.
                    ParameterValue::Const(unknown_factory.create_unknown_const().into())
                } else if let Some(expected_const_type) = expected_const_type {
                    let value = evaluate_const_param_expr_from_syn_type(
                        context.definitions,
                        context.scope_path,
                        type_,
                        &expected_const_type,
                        context.knowns,
                        context.error_level,
                    )?;
                    value.into()
                } else {
                    let type_ = syn_type_to_type(
                        context.definitions,
                        context.scope_path,
                        type_,
                        path_context,
                        context.knowns,
                        unknown_factory.as_deref_mut(),
                        context.error_level,
                    )?;
                    type_.into()
                };
                params.push(param);
            }
            syn::GenericArgument::Const(expr) => {
                let Some(expected_const_type) = expected_const_type else {
                    if expected_param.is_none() {
                        // Too many arguments; let the arity check produce the error.
                        params.push(ParameterValue::Const(ConstParameterValue::Infer));
                        continue;
                    }
                    bail!(Error::new(
                        ErrorId::ExpectedTypeParameter,
                        argument,
                        "expected a type parameter, provided const",
                        "parameter kind mismatch",
                        context.error_level,
                    ));
                };
                let value = evaluate_const_param_expr(
                    context.definitions,
                    context.scope_path,
                    expr,
                    &expected_const_type,
                    context.knowns,
                    context.error_level,
                )?;
                params.push(value.into());
            }
            syn::GenericArgument::Lifetime(lifetime) => {
                regions.push(resolve_lifetime(
                    context.definitions,
                    context.scope_path,
                    lifetime,
                    context.error_level,
                )?);
            }
            // Ignore unsupported args for now.
            syn::GenericArgument::AssocType(_)
            | syn::GenericArgument::AssocConst(_)
            | syn::GenericArgument::Constraint(_) => {}
            _ => {}
        }
    }
    if let Some(lifetime_count) = lifetime_count {
        if regions.is_empty() {
            regions.resize(lifetime_count, Region::Erased);
        } else if regions.len() != lifetime_count {
            bail!(Error::new(
                ErrorId::InvalidNumberOfGenericArguments,
                arguments,
                format!(
                    "expected {lifetime_count} lifetime argument{}, provided {}",
                    if lifetime_count == 1 { "" } else { "s" },
                    regions.len()
                ),
                "invalid number of lifetime arguments",
                context.error_level,
            ));
        }
    }
    let min_generics = item_params.iter().filter(|t| !t.has_default()).count();
    let max_generics = item_params.len();
    if params.len() < min_generics || params.len() > max_generics {
        bail!(Error::new(
            ErrorId::InvalidNumberOfGenericArguments,
            arguments,
            format!(
                "expected {}, provided {}",
                if min_generics == max_generics {
                    format!(
                        "{min_generics} parameter{}",
                        if min_generics == 1 { "" } else { "s" }
                    )
                } else {
                    format!("from {min_generics} to {max_generics} parameters")
                },
                params.len()
            ),
            "invalid number of generic arguments",
            context.error_level,
        ));
    }
    let mut new_values = Vec::new();
    // A default can name an earlier parameter, as `B` does in `struct S<A, B = A>`, so each
    // value is mapped for the defaults after it. A trait's `Self` is not known here: see
    // `TraitInstance::with_self_type`.
    let mut mapping = ParamMapping::new();
    for zipped in params.into_iter().zip_longest(item_params) {
        let (param_value, param) = match zipped {
            EitherOrBoth::Both(arg, param) => (arg, Some(param)),
            EitherOrBoth::Left(arg) => (arg, None),
            EitherOrBoth::Right(param) => (
                param
                    .default(context.definitions, context.knowns, context.error_level)?
                    .substitute_params(SubstitutionContext::new(
                        context.definitions,
                        &mapping,
                        context.knowns,
                        context.error_level,
                    ))
                    .or_err_span(&param.default_span().unwrap())?,
                Some(param),
            ),
        };
        if let Some(param) = param {
            mapping.insert_param_mapping(param.clone(), param_value.clone());
        }

        new_values.push(param_value);
    }
    Ok(GenericArguments {
        values: new_values,
        regions,
    })
}

/// Parse generic parameters of the current segment and output modified `ResolvedPath`.
pub fn apply_generic_arguments(
    ctx: &mut SegmentContext<'_>,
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
                let lifetime_count = lifetime_parameter_count(
                    ctx.interpreter
                        .require_definitions(ctx.path, ctx.error_level)?,
                    item.enum_scope_path(),
                );
                let GenericArguments {
                    values: new_args,
                    regions,
                } = parse_params(ctx, item.params(), Some(lifetime_count), None)?;
                ResolvedPath::Type(Type::Enum(
                    EnumType::new(item.enum_scope_path().clone(), new_args).with_regions(regions),
                ))
            }
            TypeNamespaceItemKind::EnumVariant(item) => {
                let arguments = parse_params(ctx, item.enum_params(), None, None)?.values;
                let type_ = EnumType::new(item.path().enum_scope.clone(), arguments);
                ResolvedPath::EnumVariant(
                    type_
                        .enum_definition(
                            ctx.interpreter
                                .require_definitions(ctx.path, ctx.error_level)?,
                            ctx.knowns,
                            ctx.error_level,
                        )
                        .or_err_span(&ctx.path.span())?
                        .variant(item.ident())?,
                )
            }
            TypeNamespaceItemKind::Struct(item) => {
                let lifetime_count = lifetime_parameter_count(
                    ctx.interpreter
                        .require_definitions(ctx.path, ctx.error_level)?,
                    item.struct_scope_path(),
                );
                let GenericArguments {
                    values: new_args,
                    regions,
                } = parse_params(ctx, item.params(), Some(lifetime_count), None)?;
                ResolvedPath::Type(Type::Struct(
                    StructType::new(item.struct_scope_path().clone(), new_args)
                        .with_regions(regions),
                ))
            }
            TypeNamespaceItemKind::Union(item) => {
                let lifetime_count = lifetime_parameter_count(
                    ctx.interpreter
                        .require_definitions(ctx.path, ctx.error_level)?,
                    item.union_scope_path(),
                );
                let GenericArguments {
                    values: new_args,
                    regions,
                } = parse_params(ctx, item.params(), Some(lifetime_count), None)?;
                ResolvedPath::Type(Type::Union(
                    UnionType::new(item.union_scope_path().clone(), new_args).with_regions(regions),
                ))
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
                let arguments = parse_params(ctx, item.explicit_params(), None, Some(item))?.values;
                ResolvedPath::Trait(TraitInstance::new(item.clone(), arguments))
            }
            TypeNamespaceItemKind::TraitAlias(_) => {
                bail!(unsupported(
                    segment,
                    "trait alias generic arguments",
                    error_level
                ));
            }
            TypeNamespaceItemKind::TypeAlias(item) => {
                let new_args = parse_params(ctx, item.params(), None, None)?.values;
                ResolvedPath::Type(
                    type_alias_to_type_with_args(
                        ctx.interpreter
                            .require_definitions(ctx.path, ctx.error_level)?,
                        item,
                        new_args,
                        ctx.knowns,
                        error_level,
                    )
                    .or_err_span(segment)?,
                )
            }
        },
        ResolvedPath::ValueNamespaceItem(item) => {
            let params = item.params(
                ctx.interpreter
                    .require_definitions(ctx.path, ctx.error_level)?,
            )?;
            let arguments = parse_params(ctx, params.params(), None, None)?.values;

            match item {
                ValueNamespaceItemKind::Function(item) => {
                    let mapping = params.create_mapping(&arguments)?;
                    let definitions = ctx
                        .interpreter
                        .require_definitions(ctx.path, ctx.error_level)?;
                    ResolvedPath::Function(
                        item.definition(definitions, error_level)?
                            .substitute_params(SubstitutionContext::new(
                                definitions,
                                &mapping,
                                ctx.knowns,
                                error_level,
                            ))
                            .or_err_span(&ctx.segment.arguments.span())?,
                    )
                }
                ValueNamespaceItemKind::Struct(item) => ResolvedPath::Type(Type::Struct(
                    StructType::new(item.struct_scope_path().clone(), arguments),
                )),
                ValueNamespaceItemKind::Variant(item) => {
                    let type_ = EnumType::new(item.path().enum_scope.clone(), arguments);
                    ResolvedPath::EnumVariant(
                        type_
                            .enum_definition(
                                ctx.interpreter
                                    .require_definitions(ctx.path, ctx.error_level)?,
                                ctx.knowns,
                                ctx.error_level,
                            )
                            .or_err_span(&ctx.path.span())?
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
                .params()
                .map(|params| params.params())
                .unwrap_or_default();
            let arguments = parse_params(ctx, params, None, None)?.values;

            match item {
                ImplItemDefinition::Method(method) => {
                    let mapping = method.as_function().params().create_mapping(&arguments)?;
                    let definitions = ctx
                        .interpreter
                        .require_definitions(ctx.path, ctx.error_level)?;
                    let new_method = method
                        .substitute_params(SubstitutionContext::new(
                            definitions,
                            &mapping,
                            ctx.knowns,
                            error_level,
                        ))
                        .or_err_span(&ctx.segment.arguments.span())?;
                    ResolvedPath::ImplItem(ImplItemDefinition::Method(new_method))
                }
                ImplItemDefinition::Const(_) => {
                    // `parse_generic_args` can only succeed if no type params were supplied,
                    // so there is nothing to change.
                    resolved.clone()
                }
                ImplItemDefinition::Type(type_) => {
                    let mapping = type_.params().create_mapping(&arguments)?;
                    let definitions = ctx
                        .interpreter
                        .require_definitions(ctx.path, ctx.error_level)?;
                    let new_type = type_
                        .substitute_params(SubstitutionContext::new(
                            definitions,
                            &mapping,
                            ctx.knowns,
                            error_level,
                        ))
                        .or_err_span(&ctx.segment.arguments.span())?;
                    ResolvedPath::ImplItem(ImplItemDefinition::Type(new_type))
                }
            }
        }
        ResolvedPath::MacroNamespaceItem(_) => {
            bail!(unsupported(segment, "macro generic arguments", error_level));
        }
        ResolvedPath::Type(type_) => {
            bail!(generics_not_allowed_err(
                segment,
                &type_.description_for_error(),
                error_level
            ));
        }
        ResolvedPath::ConstParameter(param) => {
            bail!(generics_not_allowed_err(
                segment,
                &param.description_for_error(),
                error_level
            ));
        }
        ResolvedPath::Trait(_) | ResolvedPath::EnumVariant(_) => {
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

/// Construct a type from an enum type namespace item.
///
/// If `evaluate_default` is true, optional type parameters
/// will be set to their default value. Other parameters are set
/// to `Infer` (unknown type).
pub fn enum_to_type(
    ctx: Definitions<'_>,
    item: &EnumItem,
    evaluate_default: bool,
    knowns: &Knowns,
    mut unknown_factory: Option<&mut UnknownFactory>,
    error_level: ErrorLevel,
) -> Result<EnumType> {
    let mut arguments = Vec::new();
    for param in item.params() {
        let arg = if evaluate_default && param.has_default() {
            param.default(ctx, knowns, error_level)?
        } else {
            let unknown_factory = unknown_factory.as_deref_mut().ok_or_else(|| {
                Error::new_spanless_with_secondary(
                    ErrorId::MissingGenerics,
                    format!(
                        "missing generic arguments for {}",
                        item.description_for_error()
                    ),
                    "missing generics",
                    error_level,
                )
            })?;
            param.unknown_value(unknown_factory)
        };
        arguments.push(arg);
    }
    let regions = erased_regions(ctx, item.enum_scope_path());
    Ok(EnumType::new(item.enum_scope_path().clone(), arguments).with_regions(regions))
}

/// Construct a type from a struct type namespace item.
///
/// If `evaluate_default` is true, optional type parameters
/// will be set to their default value. Other parameters are set
/// to `Infer` (unknown type).
pub fn struct_to_type(
    ctx: Definitions<'_>,
    item: &StructItem,
    evaluate_default: bool,
    knowns: &Knowns,
    mut unknown_factory: Option<&mut UnknownFactory>,
    error_level: ErrorLevel,
) -> Result<StructType> {
    let mut arguments = Vec::new();
    for param in item.params() {
        let arg = if evaluate_default && param.has_default() {
            param.default(ctx, knowns, error_level)?
        } else {
            let unknown_factory = unknown_factory.as_deref_mut().ok_or_else(|| {
                Error::new_spanless_with_secondary(
                    ErrorId::MissingGenerics,
                    format!(
                        "missing generic arguments for {}",
                        item.description_for_error()
                    ),
                    "missing generics",
                    error_level,
                )
            })?;
            param.unknown_value(unknown_factory)
        };
        arguments.push(arg);
    }
    let regions = erased_regions(ctx, item.struct_scope_path());
    Ok(StructType::new(item.struct_scope_path().clone(), arguments).with_regions(regions))
}

/// Construct a type from a union type namespace item.
///
/// If `evaluate_default` is true, optional type parameters
/// will be set to their default value. Other parameters are set
/// to `Infer` (unknown type).
pub fn union_to_type(
    ctx: Definitions<'_>,
    item: &UnionItem,
    evaluate_default: bool,
    knowns: &Knowns,
    mut unknown_factory: Option<&mut UnknownFactory>,
    error_level: ErrorLevel,
) -> Result<UnionType> {
    let mut arguments = Vec::new();
    for param in item.params() {
        let arg = if evaluate_default && param.has_default() {
            param.default(ctx, knowns, error_level)?
        } else {
            let unknown_factory = unknown_factory.as_deref_mut().ok_or_else(|| {
                Error::new_spanless_with_secondary(
                    ErrorId::MissingGenerics,
                    format!(
                        "missing generic arguments for {}",
                        item.description_for_error()
                    ),
                    "missing generics",
                    error_level,
                )
            })?;
            param.unknown_value(unknown_factory)
        };
        arguments.push(arg);
    }
    let regions = erased_regions(ctx, item.union_scope_path());
    Ok(UnionType::new(item.union_scope_path().clone(), arguments).with_regions(regions))
}

/// Construct a type from a type alias type namespace item.
///
/// If `evaluate_default` is true, optional type parameters
/// will be set to their default value. Other parameters are set
/// to `Infer` (unknown type).
pub fn type_alias_to_type(
    ctx: Definitions<'_>,
    item: &TypeAliasItem,
    evaluate_default: bool,
    knowns: &Knowns,
    mut unknown_factory: Option<&mut UnknownFactory>,
    error_level: ErrorLevel,
) -> Result<Type> {
    let mut arguments = Vec::new();
    for param in item.params() {
        let arg = if evaluate_default && param.has_default() {
            param.default(ctx, knowns, error_level)?
        } else {
            let unknown_factory = unknown_factory.as_deref_mut().ok_or_else(|| {
                Error::new_spanless_with_secondary(
                    ErrorId::MissingGenerics,
                    format!(
                        "missing generic arguments for {}",
                        item.description_for_error()
                    ),
                    "missing generics",
                    error_level,
                )
            })?;
            param.unknown_value(unknown_factory)
        };
        arguments.push(arg);
    }
    type_alias_to_type_with_args(ctx, item, arguments, knowns, error_level)
}

/// Construct a type from a type alias item and the generic arguments written at the use site.
///
/// `arguments` must have one value per parameter declared by the alias.
pub fn type_alias_to_type_with_args(
    ctx: Definitions<'_>,
    item: &TypeAliasItem,
    arguments: Vec<ParameterValue>,
    knowns: &Knowns,
    error_level: ErrorLevel,
) -> Result<Type> {
    let mut mapping = ParamMapping::new();
    for (param, arg) in item.params().iter().zip(arguments) {
        mapping.insert_param_mapping(param.clone(), arg);
    }
    item.definition(ctx, error_level)?
        .type_()
        .substitute_params(SubstitutionContext::new(ctx, &mapping, knowns, error_level))
}

/// What a path written in bound position requires of the type it is applied to.
#[derive(Debug)]
pub struct TraitBound {
    /// One trait, or every trait a trait alias stands for.
    pub traits: Vec<TraitInstance>,
    /// The associated types a trait alias gives a value to, as
    /// [`Bound::AssociatedType`]s: `Metadata = ()` for `trait Thin = Pointee<Metadata = ()>`.
    /// What is written on the path itself is not here.
    pub bindings: Vec<Bound>,
}

/// What a trait alias stands for, with its generic arguments filled in.
pub fn trait_alias_to_traits(
    ctx: Definitions<'_>,
    item: &TraitAliasItem,
    self_type: &Type,
    evaluate_default: bool,
    knowns: &Knowns,
    mut unknown_factory: Option<&mut UnknownFactory>,
    error_level: ErrorLevel,
) -> Result<TraitBound> {
    let definition = item.definition(ctx, error_level)?;
    let mut mapping = ParamMapping::new();
    mapping.insert_type_mapping(
        Type::Parameter(definition.self_param().clone()),
        self_type.clone(),
    );
    for param in item.explicit_params() {
        let arg = if evaluate_default && param.has_default() {
            param.default(ctx, knowns, error_level)?
        } else {
            let unknown_factory = unknown_factory.as_deref_mut().ok_or_else(|| {
                Error::new_spanless_with_secondary(
                    ErrorId::MissingGenerics,
                    format!(
                        "missing generic arguments for {}",
                        item.description_for_error()
                    ),
                    "missing generics",
                    error_level,
                )
            })?;
            param.unknown_value(unknown_factory)
        };
        mapping.insert_param_mapping(param.clone(), arg);
    }
    let substitution = SubstitutionContext::new(ctx, &mapping, knowns, error_level);
    let traits = definition
        .traits()
        .iter()
        .map(|trait_| trait_.substitute_params(substitution))
        .collect::<Result<_>>()?;
    // Nothing is verified: this states what a bound requires.
    let bindings = Bounds::from_items(definition.bindings().to_vec())
        .substitute_unverified(substitution)?
        .items()
        .to_vec();
    Ok(TraitBound { traits, bindings })
}

// Convert current position of path resolver from `ScopePath` to `Type`
// if possible.
pub fn scope_to_type(
    ctx: Definitions<'_>,
    scope_path: &ScopePath,
    knowns: &Knowns,
    unknown_factory: Option<&mut UnknownFactory>,
    error_level: ErrorLevel,
) -> Result<Option<Type>> {
    let Some((parent_path, ScopePathComponent::Type(ident))) = scope_path.split_last() else {
        return Ok(None);
    };
    let item = ctx
        .item_graph
        .scope(&parent_path)?
        .type_namespace
        .get(&ident)
        .context(error_level, "missing item")?;
    match &item.kind {
        TypeNamespaceItemKind::Enum(item) => Ok(Some(Type::Enum(enum_to_type(
            ctx,
            item,
            false,
            knowns,
            unknown_factory,
            error_level,
        )?))),
        TypeNamespaceItemKind::Struct(item) => Ok(Some(Type::Struct(struct_to_type(
            ctx,
            item,
            false,
            knowns,
            unknown_factory,
            error_level,
        )?))),
        TypeNamespaceItemKind::Union(item) => Ok(Some(Type::Union(union_to_type(
            ctx,
            item,
            false,
            knowns,
            unknown_factory,
            error_level,
        )?))),
        TypeNamespaceItemKind::PrimitiveType(type_) => Ok(Some(type_.clone())),
        _ => Ok(None),
    }
}

// Convert current position of path resolver from `ScopePath` to `TraitInstance`
// if possible.
//
// Note: paths with qself are handled by parsing the trait first, so there is
// no current `ScopePath` during their processing, and this function is not used for them.
// It will be used for trait paths without qself (e.g. `Default::default()`), but we don't
// support them yet.
pub fn scope_to_trait(
    ctx: &mut SegmentContext<'_>,
    scope_path: &ScopePath,
) -> Result<Option<TraitInstance>> {
    let Some((parent_path, ScopePathComponent::Trait(ident))) = scope_path.split_last() else {
        return Ok(None);
    };
    // Without a qself there is no `Self` yet: `Trait::method(receiver, ..)` leaves it to be
    // inferred from the call's arguments. `Add<Self>`-style defaults become `Add<_>`, which
    // is what inference expects to fill in.
    let self_type = if let Some(qself_type) = ctx.qself_type {
        qself_type.clone()
    } else {
        let unknown_factory = ctx.unknown_factory.as_deref_mut().ok_or_else(|| {
            Error::new(
                ErrorId::MissingQSelf,
                ctx.segment,
                "missing `Self` type in a fully qualified path",
                "explicit `Self` type is required in this context",
                ctx.error_level,
            )
        })?;
        unknown_factory.create_unknown_type().into()
    };
    let item = ctx
        .interpreter
        .item_graph()
        .scope(&parent_path)?
        .type_namespace
        .get(&ident)
        .context(ctx.error_level, "missing item")?
        .kind
        .as_trait()
        .context(ctx.error_level, "item is not trait")?;
    Ok(Some(trait_to_instance(
        ctx.interpreter
            .require_definitions(ctx.path, ctx.error_level)?,
        item.clone(),
        &self_type,
        true,
        ctx.knowns,
        ctx.error_level,
    )?))
}

/// Construct a trait instance from a trait type namespace item.
///
/// `self_type` is the type implementing the trait, as known from
/// qself part of the path or from surrounding context.
///
/// If `evaluate_default` is true, optional type parameters
/// will be set to their default value. Other parameters are set
/// to the trait's type parameters.
pub fn trait_to_instance(
    context: Definitions<'_>,
    trait_: TraitItem,
    self_type: &Type,
    evaluate_default: bool,
    knowns: &Knowns,
    error_level: ErrorLevel,
) -> Result<TraitInstance> {
    let mut arguments = Vec::new();
    let self_param = trait_.self_param();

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
    let mut mapping = ParamMapping::new();
    mapping.insert_type_mapping(Type::Parameter(self_param.clone()), self_type.clone());

    for param in trait_.explicit_params() {
        let arg = if evaluate_default && param.has_default() {
            param
                .default(context, knowns, error_level)?
                .substitute_params(SubstitutionContext::new(
                    context,
                    &mapping,
                    knowns,
                    error_level,
                ))
                .or_err_span(&param.default_span().unwrap())?
        } else {
            param.to_value()
        };

        arguments.push(arg.clone());
        mapping.insert_param_mapping(param.clone(), arg);
    }

    Ok(TraitInstance::new(trait_, arguments))
}
