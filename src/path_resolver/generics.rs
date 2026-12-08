use {
    crate::{
        bail,
        definitions::{
            Bound, Bounds, ConstParameterValue, EnumItem, ImplItemDefinition, Knowns, ParamMapping,
            Parameter, ParameterValue, Parameters, StructItem, SubstitutionContext, TraitAliasItem,
            TraitInstance, TraitItem, TypeAliasItem, UnionItem, evaluate_const_param_expr,
            evaluate_const_param_expr_from_syn_type, lifetime_param_count,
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
            EnumType, Region, StructType, TupleType, Type, TypeParseContext, UnionType,
            resolve_lifetime, syn_type_to_type,
        },
        type_check::UnknownFactory,
        well_known::WELL_KNOWN,
    },
    itertools::{EitherOrBoth, Itertools},
    syn::spanned::Spanned,
};

/// What becomes of the lifetime arguments that [`parse_param_values`] reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LifetimeParseMode {
    /// They are the values of the lifetime parameters. They are either all written or all
    /// left out.
    Keep,
    /// For a function, a method or a constructor in an expression, where what is not
    /// written is found out later. They are the values of the lifetime parameters if there
    /// is one for each, and any other number of them says nothing. The type and const
    /// arguments can be left out together then, which leaves each of those parameters
    /// standing for itself.
    KeepIfComplete,
}

/// Where the defaults of the generic parameters of an item are: with the parameters its
/// definition is made with. See [`Parameters::declared`].
#[derive(Debug, Clone, Copy)]
pub enum Defaults<'a> {
    /// The item declares none: a function, an `impl`, a trait alias.
    None,
    Enum(&'a EnumItem),
    Struct(&'a StructItem),
    Union(&'a UnionItem),
    TypeAlias(&'a TypeAliasItem),
    Trait(&'a TraitItem),
    /// The parameters of the definition are at hand.
    Known(&'a Parameters),
}

impl Defaults<'_> {
    /// The default that `param` is declared with, in terms of the parameters before it.
    fn of(
        self,
        definitions: Definitions<'_>,
        param: &Parameter,
        error_level: ErrorLevel,
    ) -> Result<ParameterValue> {
        let trait_scope_path: ScopePath;
        let (scope_path, params) = match self {
            Defaults::None => bail!(ErrorLevel::Detailed, "missing expected default"),
            Defaults::Enum(item) => (item.enum_scope_path(), item.params()),
            Defaults::Struct(item) => (item.struct_scope_path(), item.params()),
            Defaults::Union(item) => (item.union_scope_path(), item.params()),
            Defaults::TypeAlias(item) => (item.type_alias_scope_path(), item.params()),
            Defaults::Trait(item) => {
                trait_scope_path = item.trait_path().clone().into();
                (&trait_scope_path, item.all_params())
            }
            Defaults::Known(parameters) => {
                let default = parameters.default_of(param).cloned();
                return default.context(ErrorLevel::Detailed, "missing expected default");
            }
        };
        Parameters::parse_with_defaults(definitions, scope_path, params, error_level)?
            .default_of(param)
            .cloned()
            .context(ErrorLevel::Detailed, "missing expected default")
    }
}

/// Evaluate the generic arguments written on the current segment against `item_params`.
///
/// `defaults` says what the segment resolved to, as far as defaults go. Parenthesized
/// arguments are sugar for the `Fn` family, and only a resolved trait can say whether this
/// is one of them -- the name at the use site may be an alias or a trait of the user's own.
///
/// `lifetimes` is as in [`parse_param_values`].
pub fn parse_params(
    ctx: &mut SegmentContext,
    item_params: &[Parameter],
    lifetimes: LifetimeParseMode,
    defaults: Defaults<'_>,
) -> Result<Vec<ParameterValue>> {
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
            &mut ctx.parse,
            item_params,
            defaults,
            lifetimes,
            arguments,
        ),
        syn::PathArguments::Parenthesized(arguments) => {
            // `Trait(A, B) -> R` is sugar for the `Fn` family only, and accepting it for
            // anything else would silently turn its arguments into one tuple parameter.
            let is_fn_trait = match defaults {
                Defaults::Trait(trait_) => WELL_KNOWN
                    .traits
                    .all_fn_traits
                    .contains(trait_.trait_path()),
                _ => false,
            };
            if !is_fn_trait {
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
                    // The arguments declare the lifetimes they leave out themselves.
                    &mut ctx.parse.without_elision(),
                    ctx.error_level,
                )?);
            }
            // Note: return type bound is handled separately in `parse_associated_type_bindings`.
            let mut values =
                vec![ParameterValue::region(Region::Erased); lifetime_param_count(item_params)];
            values.push(ParameterValue::Type(
                TupleType::new(parsed_arguments).into(),
            ));
            Ok(values)
        }
    }
}

/// Evaluate an explicit generic argument list against a declaration's parameters.
///
/// The type and const arguments are matched positionally: a slot declared `const` evaluates
/// its argument as a const value, every other slot as a type. Parameters left unprovided
/// fall back to their defaults. Lifetime arguments can be left out altogether, and are
/// erased then. So the result always has one value per declared parameter, in the order of
/// `item_params`: the lifetimes first.
pub fn parse_param_values(
    context: ResolutionContext<'_>,
    path_context: PathContext,
    parse: &mut TypeParseContext<'_>,
    item_params: &[Parameter],
    defaults: Defaults<'_>,
    lifetimes: LifetimeParseMode,
    arguments: &syn::AngleBracketedGenericArguments,
) -> Result<Vec<ParameterValue>> {
    let lifetime_params: Vec<&Parameter> = item_params
        .iter()
        .filter(|param| param.as_lifetime().is_some())
        .collect();
    let item_params: Vec<&Parameter> = item_params
        .iter()
        .filter(|param| param.as_lifetime().is_none())
        .collect();
    let mut params = Vec::<ParameterValue>::new();
    let mut regions = Vec::<Region>::new();
    for argument in &arguments.args {
        // `None` once the arguments outrun the declaration: the arity check below reports
        // that, so don't mistake it for a slot that expects a type.
        let expected_param = item_params.get(params.len()).copied();
        let expected_const_type = expected_param
            .and_then(|p| p.as_const())
            .map(|c| c.parse_type(context.definitions, context.knowns, context.error_level))
            .transpose()?;
        match argument {
            syn::GenericArgument::Type(type_) => {
                let param = if let (Some(_), syn::Type::Infer(_), Some(unknown_factory)) = (
                    &expected_const_type,
                    type_,
                    parse.unknown_factory.as_deref_mut(),
                ) {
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
                        parse,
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
                    parse,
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
    let lifetime_count = lifetime_params.len();
    match lifetimes {
        LifetimeParseMode::Keep => {
            if regions.is_empty() {
                // Each of them is left out.
                regions.resize_with(lifetime_count, || parse.omitted_region());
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
        LifetimeParseMode::KeepIfComplete => {
            if regions.len() != lifetime_count {
                regions = vec![Region::Erased; lifetime_count];
            }
        }
    }
    let mut new_values = Vec::new();
    // A default can name an earlier parameter, as `B` does in `struct S<A, B = A>`, so each
    // value is mapped for the defaults after it. A trait's `Self` is not known here: see
    // `TraitInstance::with_self_type`.
    let mut mapping = ParamMapping::new();
    for (param, region) in lifetime_params.into_iter().zip(regions) {
        let value = ParameterValue::region(region);
        mapping.insert_param_mapping(param.clone(), value.clone());
        new_values.push(value);
    }
    if lifetimes == LifetimeParseMode::KeepIfComplete && params.is_empty() {
        new_values.extend(item_params.into_iter().map(Parameter::to_value));
        return Ok(new_values);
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
    for zipped in params.into_iter().zip_longest(item_params) {
        let (param_value, param) = match zipped {
            EitherOrBoth::Both(arg, param) => (arg, Some(param)),
            EitherOrBoth::Left(arg) => (arg, None),
            EitherOrBoth::Right(param) => (
                defaults
                    .of(context.definitions, param, context.error_level)?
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
    Ok(new_values)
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
                let new_args = parse_params(
                    ctx,
                    item.params(),
                    LifetimeParseMode::Keep,
                    Defaults::Enum(item),
                )?;
                ResolvedPath::Type(Type::Enum(EnumType::new(
                    item.enum_scope_path().clone(),
                    new_args,
                )))
            }
            TypeNamespaceItemKind::EnumVariant(item) => {
                let enum_item = ctx
                    .interpreter
                    .item_graph()
                    .enum_item(&item.path().enum_scope)?;
                let arguments = parse_params(
                    ctx,
                    item.enum_params(),
                    LifetimeParseMode::KeepIfComplete,
                    Defaults::Enum(enum_item),
                )?;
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
                let new_args = parse_params(
                    ctx,
                    item.params(),
                    LifetimeParseMode::Keep,
                    Defaults::Struct(item),
                )?;
                ResolvedPath::Type(Type::Struct(StructType::new(
                    item.struct_scope_path().clone(),
                    new_args,
                )))
            }
            TypeNamespaceItemKind::Union(item) => {
                let new_args = parse_params(
                    ctx,
                    item.params(),
                    LifetimeParseMode::Keep,
                    Defaults::Union(item),
                )?;
                ResolvedPath::Type(Type::Union(UnionType::new(
                    item.union_scope_path().clone(),
                    new_args,
                )))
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
                let arguments = parse_params(
                    ctx,
                    item.explicit_params(),
                    LifetimeParseMode::Keep,
                    Defaults::Trait(item),
                )?;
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
                let new_args = parse_params(
                    ctx,
                    item.params(),
                    LifetimeParseMode::Keep,
                    Defaults::TypeAlias(item),
                )?;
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
            let arguments = parse_params(
                ctx,
                params.params(),
                LifetimeParseMode::KeepIfComplete,
                Defaults::Known(&params),
            )?;

            match item {
                ValueNamespaceItemKind::Function(item) => {
                    ctx.note_written_arguments(&arguments);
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
            let arguments = parse_params(
                ctx,
                params,
                LifetimeParseMode::KeepIfComplete,
                Defaults::None,
            )?;

            match item {
                ImplItemDefinition::Method(method) => {
                    ctx.note_written_arguments(&arguments);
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

/// A value for each of `params` of an item that is named without generic arguments.
///
/// If `evaluate_default` is true, optional type parameters
/// will be set to their default value, which `defaults` has. Other parameters are set
/// to `Infer` (unknown type).
///
/// A lifetime is left out, which is up to the elision rules of `parse`. Where the item is
/// not named as a type of its own, those have to be left behind.
fn default_arguments(
    ctx: Definitions<'_>,
    params: &[Parameter],
    description_for_error: impl Fn() -> String,
    evaluate_default: bool,
    defaults: Defaults<'_>,
    parse: &mut TypeParseContext<'_>,
    error_level: ErrorLevel,
) -> Result<Vec<ParameterValue>> {
    let mut arguments = Vec::new();
    for param in params {
        let arg = if param.as_lifetime().is_some() {
            ParameterValue::region(parse.omitted_region())
        } else if evaluate_default && param.has_default() {
            defaults.of(ctx, param, error_level)?
        } else {
            let unknown_factory = parse.unknown_factory.as_deref_mut().ok_or_else(|| {
                Error::new_spanless_with_secondary(
                    ErrorId::MissingGenerics,
                    format!("missing generic arguments for {}", description_for_error()),
                    "missing generics",
                    error_level,
                )
            })?;
            param.unknown_value(unknown_factory)
        };
        arguments.push(arg);
    }
    Ok(arguments)
}

/// Construct a type from an enum type namespace item.
///
/// The generic arguments are as [`default_arguments`] makes them.
pub fn enum_to_type(
    ctx: Definitions<'_>,
    item: &EnumItem,
    evaluate_default: bool,
    parse: &mut TypeParseContext<'_>,
    error_level: ErrorLevel,
) -> Result<EnumType> {
    let arguments = default_arguments(
        ctx,
        item.params(),
        || item.description_for_error(),
        evaluate_default,
        Defaults::Enum(item),
        parse,
        error_level,
    )?;
    Ok(EnumType::new(item.enum_scope_path().clone(), arguments))
}

/// Construct a type from a struct type namespace item.
///
/// The generic arguments are as [`default_arguments`] makes them.
pub fn struct_to_type(
    ctx: Definitions<'_>,
    item: &StructItem,
    evaluate_default: bool,
    parse: &mut TypeParseContext<'_>,
    error_level: ErrorLevel,
) -> Result<StructType> {
    let arguments = default_arguments(
        ctx,
        item.params(),
        || item.description_for_error(),
        evaluate_default,
        Defaults::Struct(item),
        parse,
        error_level,
    )?;
    Ok(StructType::new(item.struct_scope_path().clone(), arguments))
}

/// Construct a type from a union type namespace item.
///
/// The generic arguments are as [`default_arguments`] makes them.
pub fn union_to_type(
    ctx: Definitions<'_>,
    item: &UnionItem,
    evaluate_default: bool,
    parse: &mut TypeParseContext<'_>,
    error_level: ErrorLevel,
) -> Result<UnionType> {
    let arguments = default_arguments(
        ctx,
        item.params(),
        || item.description_for_error(),
        evaluate_default,
        Defaults::Union(item),
        parse,
        error_level,
    )?;
    Ok(UnionType::new(item.union_scope_path().clone(), arguments))
}

/// Construct a type from a type alias type namespace item.
///
/// The generic arguments are as [`default_arguments`] makes them.
pub fn type_alias_to_type(
    ctx: Definitions<'_>,
    item: &TypeAliasItem,
    evaluate_default: bool,
    knowns: &Knowns,
    parse: &mut TypeParseContext<'_>,
    error_level: ErrorLevel,
) -> Result<Type> {
    let arguments = default_arguments(
        ctx,
        item.params(),
        || item.description_for_error(),
        evaluate_default,
        Defaults::TypeAlias(item),
        parse,
        error_level,
    )?;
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
    unknown_factory: Option<&mut UnknownFactory>,
    error_level: ErrorLevel,
) -> Result<TraitBound> {
    let definition = item.definition(ctx, error_level)?;
    let mut mapping = ParamMapping::new();
    mapping.insert_type_mapping(
        Type::Parameter(definition.self_param().clone()),
        self_type.clone(),
    );
    let arguments = default_arguments(
        ctx,
        item.explicit_params(),
        || item.description_for_error(),
        evaluate_default,
        Defaults::None,
        // The alias is not a type: it has no lifetimes of the place it is named in.
        &mut TypeParseContext::new(unknown_factory),
        error_level,
    )?;
    for (param, arg) in item.explicit_params().iter().zip(arguments) {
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
    // A step on the way through the path, not a type that is written.
    let parse_context = &mut TypeParseContext::new(unknown_factory);
    match &item.kind {
        TypeNamespaceItemKind::Enum(item) => Ok(Some(Type::Enum(enum_to_type(
            ctx,
            item,
            false,
            parse_context,
            error_level,
        )?))),
        TypeNamespaceItemKind::Struct(item) => Ok(Some(Type::Struct(struct_to_type(
            ctx,
            item,
            false,
            parse_context,
            error_level,
        )?))),
        TypeNamespaceItemKind::Union(item) => Ok(Some(Type::Union(union_to_type(
            ctx,
            item,
            false,
            parse_context,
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
        let unknown_factory = ctx.parse.unknown_factory.as_deref_mut().ok_or_else(|| {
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
        &mut TypeParseContext::default(),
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
/// to the trait's type parameters. The lifetimes are left out, which is up to the elision
/// rules of `parse`.
pub fn trait_to_instance(
    context: Definitions<'_>,
    trait_: TraitItem,
    self_type: &Type,
    evaluate_default: bool,
    knowns: &Knowns,
    parse: &mut TypeParseContext<'_>,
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
            Defaults::Trait(&trait_)
                .of(context, param, error_level)?
                .substitute_params(SubstitutionContext::new(
                    context,
                    &mapping,
                    knowns,
                    error_level,
                ))
                .or_err_span(&param.default_span().unwrap())?
        } else if param.as_lifetime().is_some() {
            // Nothing here says which lifetime it is.
            ParameterValue::region(parse.omitted_region())
        } else {
            param.to_value()
        };

        arguments.push(arg.clone());
        mapping.insert_param_mapping(param.clone(), arg);
    }

    Ok(TraitInstance::new(trait_, arguments))
}
