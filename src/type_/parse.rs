use {
    crate::{
        Error, ErrorId, ScopePath,
        definitions::{
            Elision, Knowns, TraitInstance, evaluate_const_param_expr, resolve_trait_object,
        },
        error::{ErrorLevel, Result, unsupported},
        packages::Definitions,
        path_resolver::{PathContext, ResolutionContext},
        type_::{ArrayType, FnType, PointerType, RefType, Region, TupleType, Type},
        type_check::UnknownFactory,
    },
    syn::{Ident, spanned::Spanned},
};

/// The lifetimes of one `for<'a>`, and of those around it.
#[derive(Debug, Clone, Copy)]
struct BoundLifetimes<'a> {
    lifetimes: &'a syn::BoundLifetimes,
    outer: Option<&'a BoundLifetimes<'a>>,
}

impl BoundLifetimes<'_> {
    fn declares(&self, name: &Ident) -> bool {
        let here = self.lifetimes.lifetimes.iter().any(|parameter| {
            matches!(parameter, syn::GenericParam::Lifetime(parameter) if parameter.lifetime.ident == *name)
        });
        here || self.outer.is_some_and(|outer| outer.declares(name))
    }
}

/// What is only so while one type is being parsed, and only for what that type itself
/// writes. It goes along with the parser, and is left behind wherever the parser turns to
/// something that is written somewhere else: the definition of an item the type names, the
/// default of a generic parameter.
///
/// The default is to parse a type that stands alone: one with nothing to infer, and with
/// nothing to say what a lifetime is that it leaves out.
#[derive(Debug, Default)]
pub struct TypeParseContext<'a> {
    /// Where an inference variable comes from for what is left to be inferred, as `_` is.
    /// Without it, leaving something to be inferred is an error.
    pub unknown_factory: Option<&'a mut UnknownFactory>,
    /// The `for<'a>` lists around what is being parsed, innermost first. Their lifetimes
    /// are declared for it and nothing else.
    bound_lifetimes: Option<&'a BoundLifetimes<'a>>,
    /// The rules for a lifetime that is left out. Without them it is erased, as in a body.
    elision: Option<&'a mut Elision>,
}

impl<'a> TypeParseContext<'a> {
    /// For a type in a body, where what is not written is inferred.
    pub fn with_unknowns(unknown_factory: &'a mut UnknownFactory) -> Self {
        Self::new(Some(unknown_factory))
    }

    /// For a type that leaves to be inferred what `unknown_factory` allows.
    pub fn new(unknown_factory: Option<&'a mut UnknownFactory>) -> Self {
        Self {
            unknown_factory,
            ..Self::default()
        }
    }

    /// For a type that `elision` has the rules for.
    pub fn with_elision(elision: &'a mut Elision) -> Self {
        Self {
            elision: Some(elision),
            ..Self::default()
        }
    }

    /// The same context, to hand on while keeping this one.
    pub fn reborrow(&mut self) -> TypeParseContext<'_> {
        TypeParseContext {
            unknown_factory: self.unknown_factory.as_deref_mut(),
            bound_lifetimes: self.bound_lifetimes,
            elision: self.elision.as_deref_mut(),
        }
    }

    /// The same, for parsing what declares the lifetimes it leaves out itself.
    pub fn without_elision(&mut self) -> TypeParseContext<'_> {
        TypeParseContext {
            elision: None,
            ..self.reborrow()
        }
    }

    /// What a lifetime is that is left out.
    pub fn elided_region(&mut self) -> Region {
        match &mut self.elision {
            Some(elision) => elision.elided(),
            None => Region::Erased,
        }
    }

    /// What a lifetime is that a path leaves out along with all the other lifetime
    /// arguments of what it names.
    pub fn omitted_region(&mut self) -> Region {
        match &mut self.elision {
            Some(elision) => elision.omitted(),
            None => Region::Erased,
        }
    }

    /// Take note of a lifetime that is written by name.
    fn note_named_lifetime(&mut self, region: &Region) {
        if let Some(elision) = &mut self.elision {
            elision.note_named(region);
        }
    }

    /// Take note of the lifetime of a reference to a type that is written `Self`.
    fn note_self_reference(&mut self, region: &Region) {
        if let Some(elision) = &mut self.elision {
            elision.note_self_reference(region);
        }
    }
}

/// What a lifetime written at `scope_path` is: `'static`, or a lifetime parameter of that
/// scope or of one around it.
///
/// `'_` is a lifetime that is left out: see [`TypeParseContext::elided_region`]. A lifetime of a
/// `for<'a>` around the type being parsed comes back erased: those are not kept. A name
/// that nothing declares is an error.
pub fn resolve_lifetime(
    context: Definitions<'_>,
    scope_path: &ScopePath,
    lifetime: &syn::Lifetime,
    parse: &mut TypeParseContext<'_>,
    error_level: ErrorLevel,
) -> Result<Region> {
    if lifetime.ident == "static" {
        parse.note_named_lifetime(&Region::Static);
        return Ok(Region::Static);
    }
    if lifetime.ident == "_" {
        return Ok(parse.elided_region());
    }
    if parse
        .bound_lifetimes
        .is_some_and(|bound| bound.declares(&lifetime.ident))
    {
        return Ok(Region::Erased);
    }
    let mut current = Some(scope_path.clone());
    while let Some(path) = current {
        // The same rule as for type parameters: an item inside a body does not see the
        // parameters of the function around it.
        if scope_path.inherits_params_from(&path)
            && let Ok(scope) = context.item_graph.scope(&path)
            && let Some(parameter) = scope.find_lifetime_param(&lifetime.ident)
        {
            let region = Region::Param(parameter.clone());
            parse.note_named_lifetime(&region);
            return Ok(region);
        }
        current = path.parent();
    }
    Err(Error::new(
        ErrorId::UndeclaredLifetime,
        lifetime,
        format!("use of undeclared lifetime name `{lifetime}`"),
        "undeclared lifetime",
        error_level,
    ))
}

/// The error for a lifetime that is left out where it cannot be.
pub fn missing_lifetime_specifier(span: &impl Spanned, level: ErrorLevel) -> Error {
    Error::new(
        ErrorId::MissingLifetimeSpecifier,
        span,
        "missing lifetime specifier",
        "expected named lifetime parameter",
        level,
    )
}

pub fn syn_type_to_type(
    context: Definitions<'_>,
    scope_path: &ScopePath,
    type_: &syn::Type,
    path_context: PathContext,
    knowns: &Knowns,
    parse: &mut TypeParseContext<'_>,
    error_level: ErrorLevel,
) -> Result<Type> {
    match type_ {
        syn::Type::Path(path) => ResolutionContext {
            definitions: context,
            scope_path,
            knowns,
            error_level,
        }
        .resolve_path_as_type(
            path.qself.as_ref(),
            &path.path,
            path_context,
            parse.reborrow(),
        ),
        syn::Type::Slice(slice) => {
            let item = syn_type_to_type(
                context,
                scope_path,
                &slice.elem,
                path_context,
                knowns,
                parse,
                error_level,
            )?;
            Ok(Type::new_slice(item))
        }
        syn::Type::Array(array) => {
            let item = syn_type_to_type(
                context,
                scope_path,
                &array.elem,
                path_context,
                knowns,
                parse,
                error_level,
            )?;
            let length = match (&array.len, &mut parse.unknown_factory) {
                // `[T; _]` in a body: the length is for inference to find.
                (syn::Expr::Infer(_), Some(unknown_factory)) => {
                    unknown_factory.create_unknown_const().into()
                }
                _ => evaluate_const_param_expr(
                    context,
                    scope_path,
                    &array.len,
                    &Type::USIZE,
                    knowns,
                    error_level,
                )?,
            };
            Ok(ArrayType::new(item, length).into())
        }
        syn::Type::Tuple(tuple) => {
            let fields = tuple
                .elems
                .iter()
                .map(|elem| {
                    syn_type_to_type(
                        context,
                        scope_path,
                        elem,
                        path_context,
                        knowns,
                        parse,
                        error_level,
                    )
                })
                .collect::<Result<Vec<_>>>()?;
            Ok(TupleType::new(fields).into())
        }
        // `(T)` is a parenthesized type rather than a one-element tuple -- which is
        // `(T,)` -- so it is just the inner type.
        syn::Type::Paren(paren) => syn_type_to_type(
            context,
            scope_path,
            &paren.elem,
            path_context,
            knowns,
            parse,
            error_level,
        ),
        // `u32 is 1..` is a `u32` restricted to a range. The restriction only
        // gives the type a niche, which is not modelled, so it is just the inner type.
        syn::Type::Pattern(pattern) => syn_type_to_type(
            context,
            scope_path,
            &pattern.ty,
            path_context,
            knowns,
            parse,
            error_level,
        ),
        syn::Type::Reference(reference) => {
            // Before the target: lifetimes that are left out are counted in the order
            // they are written.
            let region = match &reference.lifetime {
                Some(lifetime) => {
                    resolve_lifetime(context, scope_path, lifetime, parse, error_level)?
                }
                None => parse.elided_region(),
            };
            if is_self(&reference.elem) {
                parse.note_self_reference(&region);
            }
            let target = syn_type_to_type(
                context,
                scope_path,
                &reference.elem,
                path_context,
                knowns,
                parse,
                error_level,
            )?;
            Ok(RefType::new(target, reference.mutability.is_some())
                .with_region(region)
                .into())
        }
        syn::Type::Ptr(type_) => {
            let target = syn_type_to_type(
                context,
                scope_path,
                &type_.elem,
                path_context,
                knowns,
                parse,
                error_level,
            )?;
            Ok(PointerType::new(
                target,
                matches!(type_.mutability, syn::PointerMutability::Mut(_)),
            )
            .into())
        }
        // A function pointer. `extern "C"` and a `for<'a>` binder change nothing a `FnType`
        // can hold: the value is an address either way, and calling through it reaches the
        // definition that address names, not this signature. `unsafe` is kept, since it
        // decides whether a call needs an unsafe context. `...` cannot be dropped silently
        // either -- a variadic takes its arguments outside the signature, so a `FnType`
        // would misdescribe the call.
        syn::Type::FnPtr(type_) => {
            if let Some(variadic) = &type_.variadic {
                return Err(unsupported(
                    variadic,
                    "variadic function pointer",
                    error_level,
                ));
            }
            // A function pointer declares the lifetimes it leaves out itself, and those of
            // its `for<'a>` are declared for the arguments and the result.
            let bound_lifetimes = type_.lifetimes.as_ref().map(|lifetimes| BoundLifetimes {
                lifetimes,
                outer: parse.bound_lifetimes,
            });
            let mut parse = parse.without_elision();
            if let Some(bound_lifetimes) = &bound_lifetimes {
                parse.bound_lifetimes = Some(bound_lifetimes);
            }
            let parse = &mut parse;
            let arguments = type_
                .inputs
                .iter()
                .map(|argument| {
                    syn_type_to_type(
                        context,
                        scope_path,
                        &argument.ty,
                        path_context,
                        knowns,
                        parse,
                        error_level,
                    )
                })
                .collect::<Result<Vec<_>>>()?;
            let return_type = match &type_.output {
                syn::ReturnType::Default => Type::UNIT,
                syn::ReturnType::Type(_, return_type) => syn_type_to_type(
                    context,
                    scope_path,
                    return_type,
                    path_context,
                    knowns,
                    parse,
                    error_level,
                )?,
            };
            Ok(FnType::new(arguments, return_type)
                .with_unsafe(type_.unsafety.is_some())
                .into())
        }
        syn::Type::TraitObject(type_) => {
            syn_trait_object_to_type(context, scope_path, type_, knowns, parse, error_level)
        }
        syn::Type::Never(_) => Ok(Type::Never),
        syn::Type::Infer(_) => Ok(match &mut parse.unknown_factory {
            Some(unknown_factory) => unknown_factory.create_unknown_type().into(),
            // TODO: disallow
            None => Type::Infer,
        }),
        _ => Err(unsupported(type_, format!("type {type_:?}"), error_level)),
    }
}

/// Whether `type_` is written `Self`.
fn is_self(type_: &syn::Type) -> bool {
    match type_ {
        syn::Type::Paren(syn::TypeParen { elem, .. })
        | syn::Type::Group(syn::TypeGroup { elem, .. }) => is_self(elem),
        syn::Type::Path(path) => path.qself.is_none() && path.path.is_ident("Self"),
        _ => false,
    }
}

pub fn syn_return_type_to_type(
    context: Definitions<'_>,
    scope_path: &ScopePath,
    output: &syn::ReturnType,
    knowns: &Knowns,
    parse: &mut TypeParseContext<'_>,
    error_level: ErrorLevel,
) -> Result<Type> {
    match output {
        syn::ReturnType::Default => Ok(Type::UNIT),
        syn::ReturnType::Type(_, ty) => syn_type_to_type(
            context,
            scope_path,
            ty,
            PathContext::Regular,
            knowns,
            parse,
            error_level,
        ),
    }
}

/// `dyn Trait`, `dyn Iterator<Item = u8> + Send + 'static`.
///
/// Only the principal trait and the lifetime bound survive. An auto trait adds no vtable
/// slot, and `?Sized` says nothing a trait object does not already say -- so both are
/// dropped, and what is left has to be exactly one trait.
fn syn_trait_object_to_type(
    context: Definitions<'_>,
    scope_path: &ScopePath,
    type_: &syn::TypeTraitObject,
    knowns: &Knowns,
    parse: &mut TypeParseContext<'_>,
    error_level: ErrorLevel,
) -> Result<Type> {
    let mut principal: Option<(TraitInstance, &syn::Path)> = None;
    let mut region = Region::ObjectDefault;
    for bound in &type_.bounds {
        let syn::TypeParamBound::Trait(bound) = bound else {
            // `PreciseCapture`/`Verbatim` say nothing at all.
            if let syn::TypeParamBound::Lifetime(lifetime) = bound {
                region = resolve_lifetime(context, scope_path, lifetime, parse, error_level)?;
            }
            continue;
        };
        if bound.lifetimes.is_some() {
            return Err(unsupported(bound, "for<> trait bound", error_level));
        }
        if bound.maybe.is_some() {
            // `dyn Trait + ?Sized`: a trait object is never sized, so nothing to record.
            continue;
        }
        // `Self` is only consulted to fill in a default argument that names it, as in
        // `trait Tr<A = Self>`. A trait object cannot answer that -- the value would be the
        // type being built -- so it is left to be reported below as a non-concrete argument.
        let traits = ResolutionContext {
            definitions: context,
            scope_path,
            knowns,
            error_level,
        }
        .resolve_path_as_trait_bound(
            &bound.path,
            &Type::Infer,
            PathContext::Regular,
            parse.reborrow(),
        )?
        .traits;
        for trait_ in traits {
            if trait_.trait_().syn_item().modifiers.auto_token.is_some() {
                continue;
            }
            if let Some((first, _)) = &principal {
                return Err(Error::new(
                    ErrorId::NotDynCompatible,
                    bound,
                    format!(
                        "only auto traits can be added to {}, but `{}` is not one",
                        first.description_for_error(),
                        trait_,
                    ),
                    "not an auto trait",
                    error_level,
                ));
            }
            principal = Some((trait_, &bound.path));
        }
    }
    let Some((trait_, path)) = principal else {
        return Err(Error::new(
            ErrorId::NotDynCompatible,
            type_,
            "a trait object must name exactly one trait",
            "no trait named here",
            error_level,
        ));
    };
    // An argument left as an inference variable is one the resolution above could not fill
    // in: a default that names `Self`, whose value here would be the type being built.
    if trait_.params().iter().any(|param| param.has_unknowns()) {
        return Err(unsupported(
            path,
            "`Self` in a default generic argument of a trait object",
            error_level,
        ));
    }
    let bindings = associated_type_bindings(context, scope_path, path, knowns, parse, error_level)?;
    let dyn_ = resolve_trait_object(trait_, bindings, context, knowns, error_level)
        .map_err(|err| err.or_span(&type_.span()))?;
    Ok(dyn_.with_region(region).into())
}

/// The `Item = u8` of `dyn Iterator<Item = u8>`, and the `Output` the `Fn(A) -> R` sugar names.
///
/// A trait object has to fix every associated type the trait declares -- a vtable has no slot
/// that could answer `<dyn Tr as Tr>::A` later -- so unlike a bound, these are part of the
/// type rather than a constraint on it. Names are left unresolved here;
/// [`resolve_trait_object`] decides which trait each one belongs to and reports a name that
/// belongs to none, a duplicate, or one that is missing.
fn associated_type_bindings(
    context: Definitions<'_>,
    scope_path: &ScopePath,
    path: &syn::Path,
    knowns: &Knowns,
    parse: &mut TypeParseContext<'_>,
    error_level: ErrorLevel,
) -> Result<Vec<(Ident, Type)>> {
    let Some(segment) = path.segments.last() else {
        return Ok(Vec::new());
    };
    let mut output = Vec::new();
    match &segment.arguments {
        syn::PathArguments::None => {}
        syn::PathArguments::AngleBracketed(arguments) => {
            for argument in &arguments.args {
                // `AssocConst` (`Tr<N = 3>`) and `Constraint` (`Tr<A: Clone>`) are not
                // supported, here or in a bound.
                let syn::GenericArgument::AssocType(assoc) = argument else {
                    continue;
                };
                if assoc.generics.is_some() {
                    return Err(unsupported(
                        &assoc.ident,
                        "generic associated type binding",
                        error_level,
                    ));
                }
                let value = syn_type_to_type(
                    context,
                    scope_path,
                    &assoc.ty,
                    PathContext::Regular,
                    knowns,
                    parse,
                    error_level,
                )?;
                output.push((assoc.ident.clone(), value));
            }
        }
        // `dyn Fn(A) -> R` fixes `Output`, and a missing `-> R` fixes it to `()`.
        syn::PathArguments::Parenthesized(arguments) => {
            output.push((
                Ident::new("Output", segment.ident.span().clone()),
                // Like the arguments, the result declares the lifetimes it leaves out.
                syn_return_type_to_type(
                    context,
                    scope_path,
                    &arguments.output,
                    knowns,
                    &mut parse.without_elision(),
                    error_level,
                )?,
            ));
        }
    }
    Ok(output)
}
