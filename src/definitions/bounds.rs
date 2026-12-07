use {
    crate::{
        Context, ScopePath, bail,
        definitions::{ParamMapping, SubstitutionContext, TraitInstance, dyn_trait_impls},
        ensure,
        error::{Error, ErrorId, ErrorLevel, Result, unsupported},
        packages::Definitions,
        path_resolver::{PathContext, ResolutionContext, TraitBound},
        type_::{
            ClosureType, Region, Type, TypeParseContext, UnresolvedAssociatedType,
            resolve_lifetime, syn_return_type_to_type, syn_type_to_type,
        },
        well_known::WELL_KNOWN,
    },
    itertools::Itertools,
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
    std::{
        hash::{Hash, Hasher},
        iter::once,
        mem,
    },
    syn::{Ident, Token, punctuated::Punctuated, spanned::Spanned},
};

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Requirement {
    /// A type is required to implement the specified trait: `Add<u32>` in `T: Add<u32>`.
    Trait(TraitInstance),
    /// Whatever a value of the type borrows lasts at least as long as the lifetime: the
    /// `'a` of `T: 'a`.
    ///
    /// Only the borrow checker reads it. Whether a trait is implemented never depends on
    /// one, so everything else takes it to hold.
    Outlives(Region),
}

impl Requirement {
    pub fn as_trait(&self) -> Option<&TraitInstance> {
        match self {
            Requirement::Trait(trait_) => Some(trait_),
            Requirement::Outlives(_) => None,
        }
    }

    pub fn as_outlives(&self) -> Option<&Region> {
        match self {
            Requirement::Trait(_) => None,
            Requirement::Outlives(region) => Some(region),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Bound {
    /// A bound on a type parameter, e.g. `T: Trait`.
    Type {
        type_: Type,
        requirements: Vec<Requirement>,
        span: Span,
    },
    /// An equality constraint on an associated type. Examples:
    /// `T: Iterator<Item = u8>` stores `<T as Iterator>::Item == u8`;
    /// `F: Fn(u32) -> u32` stores `<F as FnOnce<(u32,)>>::Output == u32`.
    ///
    /// The projection names the trait that *declares* the associated type, which can be a
    /// supertrait of the trait named in the bound. For example, `T: IndexMut<Output = u32>`
    /// is represented here like `<T as Index>::Output = u32`.
    AssociatedType {
        projection: UnresolvedAssociatedType,
        value: Type,
        span: Span,
    },
    /// A bound on a lifetime: `'a: 'b`, which says that `longer` lasts at least as long as
    /// `shorter`. Like [`Requirement::Outlives`], only the borrow checker reads it.
    Region {
        longer: Region,
        shorter: Region,
        span: Span,
    },
}

/// Hashed without the span, because `Span` is `Eq` but not `Hash`.
///
/// Skipping a field is the safe direction: `span` still takes part in `PartialEq`, so equal
/// bounds continue to hash equally, and two bounds that differ only in span cost a hash
/// collision rather than a wrong answer.
impl Hash for Bound {
    fn hash<H: Hasher>(&self, state: &mut H) {
        mem::discriminant(self).hash(state);
        match self {
            Bound::Type {
                type_,
                requirements,
                span: _,
            } => {
                type_.hash(state);
                requirements.hash(state);
            }
            Bound::AssociatedType {
                projection,
                value,
                span: _,
            } => {
                projection.hash(state);
                value.hash(state);
            }
            Bound::Region {
                longer,
                shorter,
                span: _,
            } => {
                longer.hash(state);
                shorter.hash(state);
            }
        }
    }
}

/// Parse parameter bounds without assuming an implicit `T: Sized` bound.
/// A `where` clause does not carry the implicit bound -- the parameter's own declaration does.
/// A trait's `Self` is not `Sized` unless the trait says so.
pub fn parse_requirements(
    context: Definitions<'_>,
    scope_path: &ScopePath,
    knowns: &Knowns,
    self_type: &Type,
    bounds: &Punctuated<syn::TypeParamBound, Token![+]>,
    error_level: ErrorLevel,
) -> Result<Vec<Bound>> {
    parse_requirements_with_implicit_sized(
        context,
        scope_path,
        knowns,
        self_type,
        bounds,
        None,
        error_level,
    )
}

/// What else is known once `self_type: trait_` is: the trait's own bounds -- most commonly
/// its supertraits -- with `Self` and the trait's parameters filled in.
pub fn implied_bounds(
    context: Definitions<'_>,
    self_type: &Type,
    trait_: &TraitInstance,
    knowns: &Knowns,
    error_level: ErrorLevel,
) -> Result<Bounds> {
    trait_
        .trait_()
        .bounds(context, error_level)?
        // No need to verify: we're constructing an input requirement, not something
        // that's already known.
        .substitute_unverified(SubstitutionContext::new(
            context,
            &trait_mapping(self_type, trait_),
            knowns,
            error_level,
        ))
}

/// What is known about the associated types of `trait_` once `self_type: trait_` is: the
/// bounds their declarations carry, such as `<self_type as Float>::Int: Int` for
/// `type Int: Int;`. See [`TraitItem::item_bounds`](crate::definitions::TraitItem::item_bounds).
pub fn item_bounds(
    context: Definitions<'_>,
    self_type: &Type,
    trait_: &TraitInstance,
    knowns: &Knowns,
    error_level: ErrorLevel,
) -> Result<Bounds> {
    trait_
        .trait_()
        .item_bounds(context, error_level)?
        // No need to verify: we're constructing an input requirement, not something
        // that's already known.
        .substitute_unverified(SubstitutionContext::new(
            context,
            &trait_mapping(self_type, trait_),
            knowns,
            error_level,
        ))
}

/// Maps the trait's `Self` to `self_type`, and its parameters to the arguments of `trait_`.
fn trait_mapping(self_type: &Type, trait_: &TraitInstance) -> ParamMapping {
    let mut mapping = ParamMapping::from_param_pairs(
        trait_
            .trait_()
            .explicit_params()
            .iter()
            .cloned()
            .zip(trait_.params().iter().cloned()),
    );
    mapping.insert_type_mapping(
        trait_.trait_().self_param().clone().into(),
        self_type.clone(),
    );
    mapping
}

/// Whether `type_` is, or contains, a projection that is not resolved yet.
fn has_unresolved_projection(type_: &Type) -> bool {
    type_
        .all_inner_types()
        .any(|type_| matches!(type_, Type::AssociatedType(_)))
}

/// If `implicit_sized` is supplied, add `self_type: Sized` (with the supplied span)
/// unless `bounds` contains an explicit sizedness-related bound.
///
/// Only the declaration of a type parameter asks for that.
fn parse_requirements_with_implicit_sized(
    context: Definitions<'_>,
    scope_path: &ScopePath,
    knowns: &Knowns,
    self_type: &Type,
    bounds: &Punctuated<syn::TypeParamBound, Token![+]>,
    implicit_sized: Option<&Span>,
    error_level: ErrorLevel,
) -> Result<Vec<Bound>> {
    let mut output = Vec::new();
    // Only what the bound list names counts, not what those traits drag in: nearly every
    // trait has `PointeeSized` somewhere above it, so the transitive set says nothing about
    // what the declaration asked for.
    let mut has_explicit_sizedness = false;
    for bound in bounds {
        let current_knowns = knowns.clone().with(
            Bounds {
                items: output.clone(),
            }
            .into_knowns(),
        );
        match bound {
            syn::TypeParamBound::Trait(bound) => {
                ensure!(
                    bound.lifetimes.is_none(),
                    unsupported(bound, "for<> trait bound", error_level)
                );
                // A path in bound position names one trait, or -- if it is a trait alias --
                // every trait that alias stands for.
                let TraitBound {
                    traits,
                    bindings: alias_bindings,
                } = ResolutionContext {
                    definitions: context,
                    scope_path,
                    knowns: &current_knowns,
                    error_level,
                }
                .resolve_path_as_trait_bound(
                    &bound.path,
                    self_type,
                    PathContext::Regular,
                    TypeParseContext::default(),
                )?;
                if bound.maybe.is_some() {
                    ensure!(
                        !traits.is_empty() && traits.iter().all(is_sized_trait),
                        Error::new(
                            ErrorId::InvalidBoundModifier,
                            bound,
                            "bound modifier `?` can only be applied to `Sized`",
                            "not `Sized`",
                            error_level,
                        )
                    );
                    // `?Sized` disables implicit `Sized` bound.
                    has_explicit_sizedness = true;
                    continue;
                }
                // A trait alias stands for several traits and any arguments belong to the
                // alias rather than to one of them, so a binding could not be attributed.
                // `apply_generic_arguments` rejects arguments on an alias already; this
                // keeps one from being dropped silently if it ever stops doing so.
                ensure!(
                    traits.len() == 1
                        || bound
                            .path
                            .segments
                            .last()
                            .is_none_or(|segment| segment.arguments.is_empty()),
                    unsupported(
                        &bound.path,
                        "associated type binding on a trait alias",
                        error_level
                    )
                );
                for trait_ in traits {
                    has_explicit_sizedness |= is_sizedness_trait(&trait_);
                    let trait_bound = Bound::Type {
                        type_: self_type.clone(),
                        requirements: vec![Requirement::Trait(trait_.clone())],
                        span: bound.span().clone().into_owned(),
                    };
                    let implied =
                        implied_bounds(context, self_type, &trait_, &current_knowns, error_level)?;
                    // A binding's value can name a projection on `self_type`, so it is
                    // resolved with this bound and its supertraits already known.
                    let knowns_with_bound = current_knowns.clone().with(
                        Bounds {
                            items: once(trait_bound.clone())
                                .chain(implied.items.iter().cloned())
                                .collect(),
                        }
                        .into_knowns(),
                    );
                    let constraints = parse_associated_type_bindings(
                        context,
                        scope_path,
                        &knowns_with_bound,
                        self_type,
                        &trait_,
                        &implied,
                        &bound.path,
                        error_level,
                    )?;
                    output.push(trait_bound);
                    output.extend(implied.items);
                    output.extend(constraints);
                }
                output.extend(alias_bindings);
            }
            syn::TypeParamBound::Lifetime(lifetime) => {
                let region = resolve_lifetime(
                    context,
                    scope_path,
                    lifetime,
                    &mut TypeParseContext::default(),
                    error_level,
                )?;
                output.push(Bound::Type {
                    type_: self_type.clone(),
                    requirements: vec![Requirement::Outlives(region)],
                    span: lifetime.span(),
                });
            }
            syn::TypeParamBound::PreciseCapture(_) | syn::TypeParamBound::Verbatim(_) | _ => {}
        }
    }
    if let Some(span) = implicit_sized
        && !has_explicit_sizedness
    {
        output.push(Bound::Type {
            type_: self_type.clone(),
            requirements: vec![Requirement::Trait(sized_trait(context)?)],
            span: span.clone(),
        });
    }
    Ok(output)
}

/// The trait instance that declares the associated type `ident` for `self_type`.
///
/// `Fn` inherits `Output` from `FnOnce`, so `F: Fn(u32) -> u32` keys its constraint on
/// `<F as FnOnce<(u32,)>>::Output` -- the projection `Fn::call`'s return type substitutes to,
/// and so the only one a lookup can match. `Index` declares the `Output` that an `IndexMut`
/// bound constrains, for the same reason. The search mirrors `Packages::associated_item`: the
/// named trait first, then the supertraits `implied_bounds` elaborated, kept to the ones that
/// bound `self_type`.
fn declaring_trait(
    named: &TraitInstance,
    implied: &Bounds,
    self_type: &Type,
    ident: &Ident,
    error_level: ErrorLevel,
) -> Result<TraitInstance> {
    let mut candidates = once(named.clone())
        .chain(implied.trait_impls(self_type))
        // An associated function or const of the same name is not an answer.
        .filter(|trait_| {
            trait_
                .trait_()
                .item(ident)
                .is_ok_and(|item| item.kind.is_type())
        })
        // `FnOnce` arrives twice: once from `FnMut`'s elaboration and once transitively.
        .unique();
    let Some(found) = candidates.next() else {
        bail!(Error::new(
            ErrorId::AssociatedItemNotFound,
            ident,
            format!(
                "associated type `{ident}` not found in {}",
                named.description_for_error()
            ),
            "associated type not found",
            error_level,
        ));
    };
    ensure!(
        candidates.next().is_none(),
        Error::new(
            ErrorId::AmbiguousAssociatedItem,
            ident,
            format!("associated type `{ident}` is declared by more than one trait in scope"),
            "ambiguous associated type",
            error_level,
        )
    );
    Ok(found)
}

/// The equality constraints written on a trait bound: the `Item = u8` of
/// `Iterator<Item = u8>`, and the return type of the parenthesized `Fn` sugar.
///
/// `knowns` must already prove `self_type: trait_`, because a binding's value can name a
/// projection on `self_type` (e.g. `Iterator<Item = Self::Other>`).
#[allow(clippy::too_many_arguments)]
fn parse_associated_type_bindings(
    context: Definitions<'_>,
    scope_path: &ScopePath,
    knowns: &Knowns,
    self_type: &Type,
    trait_: &TraitInstance,
    implied_bounds: &Bounds,
    path: &syn::Path,
    error_level: ErrorLevel,
) -> Result<Vec<Bound>> {
    let Some(segment) = path.segments.last() else {
        return Ok(Vec::new());
    };
    let mut bindings = Vec::new();
    match &segment.arguments {
        syn::PathArguments::None => {}
        syn::PathArguments::AngleBracketed(arguments) => {
            for argument in &arguments.args {
                // `AssocConst` (`Trait<N = 3>`) and `Constraint` (`Iterator<Item: Clone>`)
                // are not supported yet.
                let syn::GenericArgument::AssocType(assoc) = argument else {
                    continue;
                };
                ensure!(
                    assoc.generics.is_none(),
                    unsupported(&assoc.ident, "generic associated type binding", error_level)
                );
                bindings.push((
                    assoc.ident.clone(),
                    syn_type_to_type(
                        context,
                        scope_path,
                        &assoc.ty,
                        PathContext::Regular,
                        knowns,
                        &mut TypeParseContext::default(),
                        error_level,
                    )?,
                    assoc.ident.span().clone(),
                ));
            }
        }
        syn::PathArguments::Parenthesized(arguments) => {
            // `Fn(A) -> R` constrains `Output`, and a missing `-> R` constrains it to `()`
            // rather than leaving it free -- which is what `syn_return_type_to_type` says
            // of an absent return type anyway.
            //
            // No `Fn`-family check is needed: `parse_params` already rejects parenthesized
            // arguments on every other trait.
            bindings.push((
                Ident::new("Output", segment.ident.span().clone()),
                syn_return_type_to_type(
                    context,
                    scope_path,
                    &arguments.output,
                    knowns,
                    &mut TypeParseContext::default(),
                    error_level,
                )?,
                segment.ident.span().clone(),
            ));
        }
    }
    bindings
        .into_iter()
        .map(|(ident, value, span)| {
            Ok(Bound::AssociatedType {
                projection: UnresolvedAssociatedType::new(
                    self_type.clone(),
                    declaring_trait(trait_, implied_bounds, self_type, &ident, error_level)?,
                    ident,
                ),
                value,
                span,
            })
        })
        .collect()
}

pub fn parse_bound(
    context: Definitions<'_>,
    scope_path: &ScopePath,
    knowns: &Knowns,
    type_: &syn::Type,
    bounds: &Punctuated<syn::TypeParamBound, Token![+]>,
    error_level: ErrorLevel,
) -> Result<Vec<Bound>> {
    let type_ = syn_type_to_type(
        context,
        scope_path,
        type_,
        PathContext::Regular,
        knowns,
        &mut TypeParseContext::default(),
        error_level,
    )?;

    parse_requirements(context, scope_path, knowns, &type_, bounds, error_level)
}

/// Whether the trait is `core::marker::Sized`.
fn is_sized_trait(trait_: &TraitInstance) -> bool {
    trait_.trait_().trait_path() == &WELL_KNOWN.traits.sized
}

/// Whether the trait is one of the three that say how wide a pointer to the type is.
///
/// `Sized` is one word, `MetaSized` is a pointer with metadata, and `PointeeSized` says
/// nothing at all. Naming any of them is how a declaration takes charge of its own
/// sizedness, and `?Sized` is the older spelling of the middle one.
fn is_sizedness_trait(trait_: &TraitInstance) -> bool {
    let path = trait_.trait_().trait_path();
    is_sized_trait(trait_)
        || path == &WELL_KNOWN.traits.meta_sized
        || path == &WELL_KNOWN.traits.pointee_sized
}

/// The `Sized` trait, which takes no parameters.
fn sized_trait(context: Definitions<'_>) -> Result<TraitInstance> {
    Ok(TraitInstance::new(
        context
            .item_graph
            .trait_item(&WELL_KNOWN.traits.sized)?
            .clone(),
        Vec::new(),
    ))
}

pub fn parse_type_param(
    context: Definitions<'_>,
    scope_path: &ScopePath,
    knowns: &Knowns,
    param: &syn::TypeParam,
    error_level: ErrorLevel,
) -> Result<Vec<Bound>> {
    let syn_type = syn::Type::Path(syn::TypePath {
        attrs: Vec::new(),
        qself: None,
        path: syn::Path {
            leading_colon: None,
            segments: [syn::PathSegment {
                ident: param.ident.clone(),
                arguments: syn::PathArguments::None,
            }]
            .into_iter()
            .collect(),
        },
    });
    let type_ = syn_type_to_type(
        context,
        scope_path,
        &syn_type,
        PathContext::Regular,
        knowns,
        &mut TypeParseContext::default(),
        error_level,
    )?;
    // A type parameter is `Sized` unless its own bound list says otherwise. Nothing in the
    // source states the implicit bound, so it is added here -- it is what makes `*const T`
    // a thin pointer, and what `?Sized` takes away.
    parse_requirements_with_implicit_sized(
        context,
        scope_path,
        knowns,
        &type_,
        &param.bounds,
        Some(param.ident.span()),
        error_level,
    )
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub struct Bounds {
    items: Vec<Bound>,
}

/// Decide `type_: trait_instance` where the compiler/interpreter, not an `impl`, is what provides the
/// answer: the sizedness traits, `Destruct`, `FnPtr`, `Tuple`, a trait object's own traits,
/// `Copy`/`Clone` for tuples, and the `Fn*` traits of function pointers and closures.
///
/// Returns `true` when the bound holds, an error when it is refuted,
/// and `false` when nothing here decides it and the impl search has to.
pub fn verify_builtin_bound(
    context: SubstitutionContext<'_>,
    type_: &Type,
    trait_instance: &TraitInstance,
    span: &Span,
) -> Result<bool> {
    let trait_ = trait_instance.trait_().trait_path();
    // The sizedness traits are compiler builtins: `core` declares them with
    // `#[rustc_deny_explicit_impl]` and carries no impl for any of them. Every `T: Sized`
    // drags `T: MetaSized` and `T: PointeeSized` along as supertraits, and those two hold
    // for everything rintr can represent, so they are taken on faith.
    if trait_ == &WELL_KNOWN.traits.pointee_sized || trait_ == &WELL_KNOWN.traits.meta_sized {
        return Ok(true);
    }
    // `Sized` is decided from the shape of the type rather than from an impl. Deciding it
    // is what keeps a blanket `impl<T: Sized> Pointee for T` from being a candidate for
    // `[u8]`, which the slice impl is for.
    if trait_ == &WELL_KNOWN.traits.sized {
        ensure!(
            !type_.is_unsized(),
            Error::new_spanless_with_secondary(
                ErrorId::TraitBoundNotSatisfied,
                format!(
                    "the size for values of type `{type_}` cannot be known at compilation time"
                ),
                "doesn't have a size known at compile-time",
                context.error_level,
            )
            .with_detail(span, "trait bound introduced here")
        );
        return Ok(true);
    }

    // A trait object implements its own trait, and every supertrait of it.
    // The compiler generates these impls, so `core` has none to find --
    // and this is what lets a `T: Tr + ?Sized`
    // parameter be instantiated with `dyn Tr`.
    //
    // Falling through rather than refusing when nothing matches: `impl Debug for dyn Error`
    // is an ordinary impl written for the trait object like any other type.
    if let Type::Dyn(dyn_) = type_
        && dyn_trait_impls(
            dyn_,
            context.definitions,
            context.knowns,
            context.error_level,
        )?
        .contains(trait_instance)
    {
        return Ok(true);
    }

    // Every type implements `Destruct`.
    if trait_ == &WELL_KNOWN.traits.destruct {
        return Ok(true);
    }

    // `FnPtr` is a compiler builtin too -- declared with `#[rustc_deny_explicit_impl]` and
    // implemented for nothing in `core` -- and only a function pointer satisfies it. Deciding
    // it from the shape of the type is what keeps `core`'s blanket
    // `impl<F: FnPtr> PartialEq for F` out of the candidate list for every other type: taken
    // on faith it conflicts with the type's own `PartialEq` impl.
    if trait_ == &WELL_KNOWN.traits.fn_ptr
        && !type_.is_parameter()
        && !type_.is_associated_type()
        && !type_.is_inference_variable()
    {
        ensure!(
            type_.as_fn().is_some(),
            Error::new_spanless_with_secondary(
                ErrorId::TraitBoundNotSatisfied,
                format!("the trait bound `{type_}: {trait_instance}` is not satisfied"),
                "unsatisfied trait bound",
                context.error_level,
            )
            .with_detail(span, "trait bound introduced here")
        );
        return Ok(true);
    }

    // `Copy`/`Clone` for tuples are derived by the compiler rather than written in `core`,
    // so there is no impl to find: a tuple has them when every field does.
    if (trait_ == &WELL_KNOWN.traits.copy || trait_ == &WELL_KNOWN.traits.clone)
        && let Some(tuple) = type_.as_tuple()
    {
        for field in tuple.fields() {
            verify_bound(context, field, trait_instance, span)?;
        }
        return Ok(true);
    }

    if trait_ == &WELL_KNOWN.traits.tuple && type_.is_tuple() {
        return Ok(true);
    }

    let fn_traits = [
        &WELL_KNOWN.traits.fn_,
        &WELL_KNOWN.traits.fn_mut,
        &WELL_KNOWN.traits.fn_once,
    ];

    if fn_traits.contains(&trait_)
        && trait_instance.params().len() == 1
        && let Some(trait_fn_args) = trait_instance.params()[0]
            .as_type()
            .and_then(|t| t.as_tuple())
    {
        if let Type::Fn(type_) = &type_
            && !type_.is_unsafe()
            && type_.arguments().len() == trait_fn_args.fields().len()
            && type_
                .arguments()
                .iter()
                .zip(trait_fn_args.fields())
                .all(|(type_arg, trait_arg)| type_arg == trait_arg)
        {
            // Note: return type is handled as a separate `Bound::AssociatedType` constraint.
            return Ok(true);
        }

        if let Type::Struct(type_) = &type_
            && type_.is_closure()
        {
            let resolved_closures = context
                .definitions
                .package_caches(type_.owner_package())?
                .resolved_closures
                .lock();
            let closure = resolved_closures
                .get(&ClosureType::new(type_.struct_scope_path().clone()))
                .context(context.error_level, "unresolved closure type")?;
            let function = if trait_ == &WELL_KNOWN.traits.fn_ {
                closure.fn_.as_ref()
            } else if trait_ == &WELL_KNOWN.traits.fn_mut {
                closure.fn_mut.as_ref()
            } else {
                Some(&closure.fn_once)
            };
            // The registry holds the closure in its original (unsubstituted) form,
            // so first we need to apply the type's current parameter values.
            let mapping = closure
                .struct_definition
                .params()
                .create_mapping(type_.params())?;
            let arguments = function.map(|function| {
                // Skip first argument (receiver).
                function.fn_type().arguments()[1..].to_vec()
            });
            drop(resolved_closures);
            if let Some(arguments) = arguments
                && arguments.len() == trait_fn_args.fields().len()
            {
                let substitution = SubstitutionContext {
                    mapping: &mapping,
                    ..context
                };
                let matches = arguments
                    .iter()
                    .zip(trait_fn_args.fields())
                    .map(|(type_arg, trait_arg)| {
                        Ok(type_arg.substitute_params(substitution)? == *trait_arg)
                    })
                    .collect::<Result<Vec<_>>>()?;
                if matches.into_iter().all(|matched| matched) {
                    // Note: return type is handled as a separate `Bound::AssociatedType` constraint.
                    return Ok(true);
                }
            }
        }
    }

    Ok(false)
}

/// Whether `type_` satisfies `type_: trait_instance`, deciding the compiler builtins from the
/// shape of the type and everything else from the impl search.
pub fn verify_bound(
    context: SubstitutionContext<'_>,
    type_: &Type,
    trait_instance: &TraitInstance,
    span: &Span,
) -> Result<()> {
    if verify_builtin_bound(context, type_, trait_instance, span)? {
        return Ok(());
    }
    let trait_ = trait_instance.trait_().trait_path();

    if type_.has_unknowns()
        || trait_instance.has_unknowns()
        || type_.has_params()
        || trait_instance.has_type_params()
    {
        // A bare inference variable or parameter has no shape to search by, and a bound the
        // caller declared answers for whatever the parameter turns out to be, so in both
        // cases every impl of the trait is still a possible answer.
        if type_.is_inference_variable()
            || type_.is_parameter()
            || context
                .knowns
                .trait_impls(type_)
                .iter()
                .any(|known| known.trait_().trait_path() == trait_)
        {
            // Nothing to decide yet. An inference variable may still turn into anything, and a
            // generic parameter is only filled in per call site -- the bound travels on as a
            // requirement and is verified once the substitution that settles it happens.
            return Ok(());
        }
        // Only a search that definitively came back empty refutes: a search that could not
        // be carried out at all leaves the question open.
        ensure!(
            context
                .definitions
                .find_trait_impl(
                    type_,
                    trait_instance.into(),
                    context.knowns,
                    ErrorLevel::Minimal,
                )
                .is_ok_and(|impl_| impl_.is_some()),
            Error::new_spanless_with_secondary(
                ErrorId::TraitBoundNotSatisfied,
                format!("the trait bound `{type_}: {trait_instance}` is not satisfied"),
                "unsatisfied trait bound",
                context.error_level,
            )
            .with_detail(span, "trait bound introduced here")
        );
        return Ok(());
    }
    if context.knowns.trait_impls(type_).contains(trait_instance) {
        return Ok(());
    }

    context
        .definitions
        .trait_impl(
            type_,
            (trait_instance).into(),
            context.knowns,
            context.error_level,
        )
        .map_err(|err| {
            Error::new_spanless_with_secondary(
                ErrorId::TraitBoundNotSatisfied,
                format!(
                    "the trait bound `{}: {}` is not satisfied",
                    type_, trait_instance
                ),
                "unsatisfied trait bound",
                context.error_level,
            )
            .with_detail(span, "trait bound introduced here")
            .with_details(err.details())
        })?;

    Ok(())
}

/// The bounds on a lifetime: each of `bounds` is one that `longer` lasts at least as long as.
fn parse_region_bounds<'a>(
    context: Definitions<'_>,
    scope_path: &ScopePath,
    longer: &syn::Lifetime,
    bounds: impl IntoIterator<Item = &'a syn::Lifetime>,
    error_level: ErrorLevel,
) -> Result<Vec<Bound>> {
    let longer = resolve_lifetime(
        context,
        scope_path,
        longer,
        &mut TypeParseContext::default(),
        error_level,
    )?;
    bounds
        .into_iter()
        .map(|bound| {
            Ok(Bound::Region {
                longer: longer.clone(),
                shorter: resolve_lifetime(
                    context,
                    scope_path,
                    bound,
                    &mut TypeParseContext::default(),
                    error_level,
                )?,
                span: bound.span(),
            })
        })
        .collect()
}

impl Bounds {
    pub const EMPTY: Self = Self { items: Vec::new() };

    pub fn empty() -> Self {
        Self { items: Vec::new() }
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn from_items(items: Vec<Bound>) -> Self {
        Self { items }
    }

    pub fn append(&mut self, other: &Self) {
        self.items.extend_from_slice(&other.items);
    }

    pub fn add(&mut self, bound: Bound) {
        self.items.push(bound);
    }

    pub fn parse(
        context: Definitions<'_>,
        scope_path: &ScopePath,
        knowns: &Knowns,
        syn_generics: &syn::Generics,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        let mut items = Vec::new();
        for param in &syn_generics.params {
            let current_knowns = knowns.clone().with(
                Self {
                    items: items.clone(),
                }
                .into_knowns(),
            );
            match param {
                syn::GenericParam::Type(param) => {
                    items.extend(parse_type_param(
                        context,
                        scope_path,
                        &current_knowns,
                        param,
                        error_level,
                    )?);
                }
                syn::GenericParam::Lifetime(param) => {
                    items.extend(parse_region_bounds(
                        context,
                        scope_path,
                        &param.lifetime,
                        &param.bounds,
                        error_level,
                    )?);
                }
                syn::GenericParam::Const(_) => {}
            }
        }
        for item in syn_generics.where_clause.iter().flat_map(|w| &w.predicates) {
            let current_knowns = knowns.clone().with(
                Self {
                    items: items.clone(),
                }
                .into_knowns(),
            );
            match item {
                syn::WherePredicate::Lifetime(item) => {
                    items.extend(parse_region_bounds(
                        context,
                        scope_path,
                        &item.lifetime,
                        &item.bounds,
                        error_level,
                    )?);
                }
                syn::WherePredicate::Type(item) => {
                    ensure!(
                        item.lifetimes.is_none(),
                        unsupported(item, "for<> trait bound", error_level)
                    );
                    items.extend(parse_bound(
                        context,
                        scope_path,
                        &current_knowns,
                        &item.bounded_ty,
                        &item.bounds,
                        error_level,
                    )?);
                }
                _ => {}
            }
        }
        Ok(Self { items })
    }

    /// Create a clone of this set of bounds with all types within
    /// substituted according to `context.mapping`.
    ///
    /// After substitution, any bounds that only contain concrete types
    /// are evaluated. If any bound fails, this function returns an error.
    /// A lifetime bound is not evaluated: that is for the borrow checker, which reads the
    /// bounds as they are declared.
    /// All that succeed are removed from the output `Bounds`.
    ///
    /// Bounds that still contain type parameters after substitution are
    /// kept in the output `Bounds`.
    ///
    /// `context.knowns` holds the bounds of the enclosing items, already
    /// substituted.
    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Bounds> {
        self.substitute_params_internal(context, true)
    }

    /// Like [`Self::substitute_params`], but without evaluating any bound: every bound is
    /// kept in the output, whether or not it holds.
    ///
    /// This is for a set of bounds that states what has to be proven, or what is assumed,
    /// rather than something to check right now.
    pub fn substitute_unverified(&self, context: SubstitutionContext<'_>) -> Result<Bounds> {
        self.substitute_params_internal(context, false)
    }

    fn substitute_params_internal(
        &self,
        context: SubstitutionContext<'_>,
        verify_requirements: bool,
    ) -> Result<Bounds> {
        let mut new_items = Vec::new();
        for bound in &self.items {
            let (type_, requirements, span) = match bound {
                Bound::Type {
                    type_,
                    requirements,
                    span,
                } => (type_, requirements, span),
                Bound::AssociatedType {
                    projection,
                    value,
                    span,
                } => {
                    // Only the projection's components are substituted: promoting it here
                    // would consult the very constraint being substituted and drop it from
                    // the knowns it belongs to.
                    let new_projection = projection.substitute_params_only(context)?;
                    let new_value = value.substitute_params(context)?;
                    // Compared only once both sides are settled, so plain equality is the
                    // right test. `has_params` catches a parameter or an unresolved
                    // projection and `has_unknowns` an inference variable or an unsuffixed
                    // literal's integer -- neither predicate covers the other.
                    if verify_requirements
                        && !new_value.has_params()
                        && !new_value.has_unknowns()
                        && let Some(resolved) = new_projection.resolved_value(context)
                        && !resolved.has_params()
                        && !resolved.has_unknowns()
                        && resolved != new_value
                    {
                        bail!(
                            Error::new_spanless_with_secondary(
                                ErrorId::TraitBoundNotSatisfied,
                                format!(
                                    "type mismatch resolving `{new_projection} == {new_value}`"
                                ),
                                format!("expected `{new_value}`, found `{resolved}`"),
                                context.error_level,
                            )
                            .with_detail(span, "associated type bound introduced here")
                        );
                    }
                    // Kept even once verified, so that `Knowns::substitute_params` carries it
                    // into each instantiation.
                    new_items.push(Bound::AssociatedType {
                        projection: new_projection,
                        value: new_value,
                        span: span.clone(),
                    });
                    continue;
                }
                Bound::Region {
                    longer,
                    shorter,
                    span,
                } => {
                    new_items.push(Bound::Region {
                        longer: context.mapping.substitute_region(longer),
                        shorter: context.mapping.substitute_region(shorter),
                        span: span.clone(),
                    });
                    continue;
                }
            };
            let new_type = type_.substitute_params(context)?;
            let mut new_requirements = Vec::new();
            for requirement in requirements {
                match requirement {
                    Requirement::Trait(trait_instance) => {
                        let new_trait_instance = trait_instance.substitute_params(context)?;
                        if verify_requirements {
                            verify_bound(context, &new_type, &new_trait_instance, span)?;
                        }
                        new_requirements.push(Requirement::Trait(new_trait_instance.clone()));
                    }
                    Requirement::Outlives(region) => {
                        let region = context.mapping.substitute_region(region);
                        new_requirements.push(Requirement::Outlives(region));
                    }
                }
            }
            if !new_requirements.is_empty() {
                new_items.push(Bound::Type {
                    type_: new_type,
                    requirements: new_requirements,
                    span: span.clone(),
                });
            }
        }

        Ok(Bounds { items: new_items })
    }

    pub fn trait_impls(&self, type_: &Type) -> Vec<TraitInstance> {
        let mut output = Vec::new();
        for bound in &self.items {
            let Bound::Type {
                type_: bound_type,
                requirements,
                ..
            } = bound
            else {
                // Neither an equality constraint nor a lifetime bound proves a trait.
                continue;
            };
            if bound_type == type_ {
                output.extend(
                    requirements
                        .iter()
                        .filter_map(Requirement::as_trait)
                        .cloned(),
                );
            }
        }
        output
    }

    /// Known value of an associated type, if specified in the bounds.
    ///
    /// Matched exactly first. Then, because a trait instance at the use site can still be
    /// catching up with the one the bound named -- `t[0]` asks for
    /// `<T as Index<{integer}>>::Output` a pass before the index literal settles on `usize`
    /// -- a looser match on the self type, the declaring trait and the name is accepted, but
    /// only when every candidate it finds agrees. `Index<usize, Output = i64>` alongside
    /// `Index<Range<usize>, Output = [i64]>` leaves the projection unresolved rather than
    /// picking one of them.
    pub fn associated_type_value(&self, projection: &UnresolvedAssociatedType) -> Option<&Type> {
        let constraints = || {
            self.items.iter().filter_map(|bound| match bound {
                Bound::AssociatedType {
                    projection, value, ..
                } => Some((projection, value)),
                Bound::Type { .. } | Bound::Region { .. } => None,
            })
        };
        if let Some((_, value)) = constraints().find(|(candidate, _)| *candidate == projection) {
            return Some(value);
        }
        // Arguments that are all known and still don't match name another instance:
        // `<T as BitOr<W<T>>>::Output` is not `<T as BitOr<T>>::Output`.
        if !projection.trait_().has_unknowns() {
            return None;
        }
        let mut loose = constraints().filter(|(candidate, _)| {
            candidate.ident() == projection.ident()
                && candidate.trait_().trait_() == projection.trait_().trait_()
                && candidate.self_type() == projection.self_type()
        });
        let (_, value) = loose.next()?;
        loose.all(|(_, other)| other == value).then_some(value)
    }

    /// Every equality constraint as a rewrite of its projection.
    ///
    /// For callers that have to substitute an item whose own knowns replace theirs
    /// (e.g `FunctionDefinition::substitute_params_inner`) because `context.mapping`
    /// survives that swap and the knowns do not.
    pub fn associated_type_mapping(&self) -> ParamMapping {
        ParamMapping::from_type_pairs(self.items.iter().filter_map(|bound| match bound {
            Bound::AssociatedType {
                projection, value, ..
            } => Some((Type::from(projection.clone()), value.clone())),
            Bound::Type { .. } | Bound::Region { .. } => None,
        }))
    }

    /// Drop the bounds that name a projection which is not resolved yet.
    ///
    /// Such a bound is a trap to record as known when it projects on the type it is
    /// attached to: `Result<T, E>: FromResidual<<Result<T, E> as Try>::Residual>` sends
    /// every later substitution of it to the `Try` impl to resolve the projection, which
    /// substitutes its own bounds and asks again. Nothing matches it by instance while the
    /// projection is unresolved anyway.
    ///
    /// An equality constraint is exempt. Its left side is a projection by construction, so
    /// the filter would drop every one of them. What the filter guards against is a
    /// `Requirement::Trait` whose bounded type names a projection -- matching that by trait
    /// instance sends the next substitution into the impl that would resolve the projection.
    /// Nothing matches an equality constraint by instance: only `associated_type_value`
    /// reads it, and that resolves no impls and re-enters no substitution.
    pub fn without_unresolved_projections(mut self) -> Bounds {
        self.items.retain(|bound| {
            let Bound::Type {
                type_,
                requirements,
                ..
            } = bound
            else {
                return true;
            };
            !has_unresolved_projection(type_)
                && requirements.iter().all(|requirement| match requirement {
                    Requirement::Trait(trait_) => !trait_
                        .params()
                        .iter()
                        .filter_map(|param| param.as_type())
                        .any(has_unresolved_projection),
                    Requirement::Outlives(_) => true,
                })
        });
        self
    }

    pub fn with_bounds(mut self, other: Vec<Bound>) -> Bounds {
        self.items.extend(other);
        self
    }

    /// Add the bounds declared on the associated types of every trait a parameter or a
    /// projection is bounded by: with `T: Float`, `<T as Float>::Int: Int` holds too.
    ///
    /// A concrete type needs none of this, since its impl resolves the projection.
    ///
    /// The added bounds are not elaborated with item bounds of their own: see
    /// [`TraitItem::item_bounds`](crate::definitions::TraitItem::item_bounds).
    pub fn with_item_bounds(
        mut self,
        context: Definitions<'_>,
        knowns: &Knowns,
        error_level: ErrorLevel,
    ) -> Bounds {
        let mut added = Vec::new();
        for bound in &self.items {
            let Bound::Type {
                type_,
                requirements,
                ..
            } = bound
            else {
                continue;
            };
            if !type_.is_parameter() && !type_.is_associated_type() {
                continue;
            }
            for trait_ in requirements.iter().filter_map(Requirement::as_trait) {
                match item_bounds(context, type_, trait_, knowns, error_level) {
                    Ok(bounds) => added.extend(bounds.items),
                    // Like an unparsed supertrait in a trait impl, a bound that cannot be
                    // worked out stays unknown rather than failing the scope.
                    Err(error) => {
                        tracing::trace!(?error, %type_, %trait_, "failed to add item bounds");
                    }
                }
            }
        }
        self.items.extend(added);
        self
    }

    pub fn to_knowns(&self) -> Knowns {
        self.clone().into_knowns()
    }

    pub fn into_knowns(self) -> Knowns {
        Knowns {
            assumed: self.items.iter().flat_map(assumed_facts).collect(),
            bounds: self,
        }
    }

    /// These bounds as facts that hold for a reason that can be looked up, like the
    /// header of an `impl`: none of them is [assumed](Knowns::assumes).
    pub fn into_looked_up_knowns(self) -> Knowns {
        Knowns {
            assumed: Vec::new(),
            bounds: self,
        }
    }

    pub fn to_knowns_with(&self, other: &Knowns) -> Knowns {
        self.clone().into_knowns().with(other.clone())
    }

    pub fn items(&self) -> &[Bound] {
        &self.items
    }
}

/// The `type: trait` facts that `bound` states.
fn assumed_facts(bound: &Bound) -> Vec<(Type, TraitInstance)> {
    match bound {
        Bound::Type {
            type_,
            requirements,
            ..
        } => requirements
            .iter()
            .filter_map(Requirement::as_trait)
            .map(|trait_| (type_.clone(), trait_.clone()))
            .collect(),
        Bound::AssociatedType { .. } | Bound::Region { .. } => Vec::new(),
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub struct Knowns {
    bounds: Bounds,
    /// The `type: trait` facts among `bounds` that the code they apply to assumes: the
    /// bounds of the items around it, as they are written, and what follows from them.
    ///
    /// The rest hold for a reason that can be looked up: the header of the `impl` the
    /// code is in, which holds through that `impl`, and the bounds of an item with values
    /// put in place of its parameters, which were proven where the values were given.
    assumed: Vec<(Type, TraitInstance)>,
}

impl Knowns {
    pub const EMPTY: Self = Self {
        bounds: Bounds::EMPTY,
        assumed: Vec::new(),
    };

    pub fn empty() -> Self {
        Self::EMPTY
    }

    pub fn is_empty(&self) -> bool {
        self.bounds.is_empty()
    }

    /// Whether `type_: trait_` is assumed to hold, as opposed to holding through an `impl`
    /// that can be looked up.
    ///
    /// What is assumed says all there is to know about the associated types of `trait_`
    /// for `type_`: an `impl` that applies as well has bounds of its own, and nothing says
    /// that they hold.
    ///
    /// A fact that names no generic parameter is not one of these: whether `u8: Tr` holds
    /// is the same everywhere.
    pub fn assumes(&self, type_: &Type, trait_: &TraitInstance) -> bool {
        if !type_.has_params() && !trait_.params().iter().any(|value| value.has_params()) {
            return false;
        }
        self.assumed
            .iter()
            .any(|(assumed_type, assumed_trait)| assumed_type == type_ && assumed_trait == trait_)
    }

    pub fn with(mut self, other: Knowns) -> Knowns {
        self.bounds.items.extend(other.bounds.items);
        self.assumed.extend(other.assumed);
        self
    }

    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Knowns> {
        Ok(Self {
            bounds: self.bounds.substitute_unverified(context)?,
            assumed: Vec::new(),
        })
    }

    pub fn trait_impls(&self, type_: &Type) -> Vec<TraitInstance> {
        self.bounds.trait_impls(type_)
    }

    /// Returns a copy of `self` with `type_: trait_` requirement removed,
    /// keeping everything else.
    pub fn without_trait_impl(&self, type_: &Type, trait_: &TraitInstance) -> Knowns {
        let mut items = Vec::with_capacity(self.bounds.items.len());
        for bound in &self.bounds.items {
            match bound {
                Bound::Type {
                    type_: bound_type,
                    requirements,
                    span,
                } if bound_type == type_ => {
                    let requirements = requirements
                        .iter()
                        .filter(|requirement| requirement.as_trait() != Some(trait_))
                        .cloned()
                        .collect_vec();
                    if !requirements.is_empty() {
                        items.push(Bound::Type {
                            type_: bound_type.clone(),
                            requirements,
                            span: span.clone(),
                        });
                    }
                }
                _ => items.push(bound.clone()),
            }
        }
        Knowns {
            bounds: Bounds { items },
            assumed: self
                .assumed
                .iter()
                .filter(|(assumed_type, assumed_trait)| {
                    assumed_type != type_ || assumed_trait != trait_
                })
                .cloned()
                .collect(),
        }
    }

    pub fn associated_type_value(&self, projection: &UnresolvedAssociatedType) -> Option<&Type> {
        self.bounds.associated_type_value(projection)
    }

    pub fn associated_type_mapping(&self) -> ParamMapping {
        self.bounds.associated_type_mapping()
    }

    /// Add a bound that holds for a reason that can be looked up: the header of an
    /// `impl`, for the code in it.
    pub fn add(&mut self, bound: Bound) {
        self.bounds.add(bound);
    }

    /// Add a bound that the code these apply to assumes: `Self: Trait`, for the code in a
    /// trait.
    pub fn add_assumed(&mut self, bound: Bound) {
        self.assumed.extend(assumed_facts(&bound));
        self.bounds.add(bound);
    }

    pub fn as_bounds(&self) -> &Bounds {
        &self.bounds
    }

    /// Whether `bound`, one of another impl's, holds wherever this `Knowns` applies.
    pub fn implies(&self, bound: &Bound, substitution: SubstitutionContext<'_>) -> bool {
        match bound {
            Bound::Type {
                type_,
                requirements,
                ..
            } => {
                let Ok(type_) = type_.substitute_params(substitution) else {
                    return false;
                };
                requirements.iter().all(|requirement| {
                    // A lifetime bound is not for this to decide.
                    let Some(trait_instance) = requirement.as_trait() else {
                        return true;
                    };
                    let Ok(trait_instance) = trait_instance.substitute_params(substitution) else {
                        return false;
                    };
                    if self.trait_impls(&type_).contains(&trait_instance) {
                        return true;
                    }
                    // The strict check still waves a bound on a bare parameter through,
                    // so for one of those only `self`'s own bounds count.
                    if type_.is_parameter() || type_.is_associated_type() {
                        return false;
                    }
                    let mut single = Bounds::empty();
                    single.add(Bound::Type {
                        type_: type_.clone(),
                        requirements: vec![Requirement::Trait(trait_instance)],
                        span: proc_macro2::Span::call_site(),
                    });
                    single.substitute_params(substitution).is_ok()
                })
            }
            Bound::AssociatedType {
                projection, value, ..
            } => {
                let resolved = Type::from(projection.clone()).substitute_params(substitution);
                let value = value.substitute_params(substitution);
                matches!((resolved, value), (Ok(resolved), Ok(value)) if resolved == value)
            }
            // Not for this to decide either.
            Bound::Region { .. } => true,
        }
    }
}
