//! Which traits can be made into trait objects, and which of their methods get a vtable slot.
//!
//! Rust calls this dyn compatibility (it used to be called object safety). The rules exist
//! to forbid operations that cannot be done through a vtable.
//!
//! Everything here reads the [`TraitDefinition`](super::TraitDefinition) that
//! [`TraitInstance::definition`] produces, so the trait's generic arguments are already
//! applied. None of the rules needs them to be concrete, which is what lets `dyn Tr<T>` be
//! checked inside a generic body.

use {
    crate::{
        Error, ErrorId,
        definitions::{
            ImplItemDefinition, Knowns, MethodDefinition, ParamMapping, SubstitutionContext,
            TraitInstance, bounds::implied_bounds,
        },
        error::{ErrorLevel, Result, unsupported_spanless},
        infer::erase_regions_in_trait,
        packages::Definitions,
        type_::{AssociatedTypeKey, DynType, Type, UnresolvedAssociatedType},
        well_known::WELL_KNOWN,
    },
    std::sync::Arc,
    syn::Ident,
};

/// Whether a trait's item can be reached through a trait object.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DynCompatibility {
    /// Gets a vtable slot.
    Dispatchable,
    /// `where Self: Sized` opts the item out. Not an error: the trait stays dyn compatible,
    /// and the item simply cannot be called on a trait object.
    ExcludedBySized,
    /// This item cannot be dispatched, which makes the whole trait dyn incompatible.
    /// The payload contains the error message.
    Incompatible(&'static str),
}

/// Build the `dyn Trait` type for a principal trait and the bindings written on it.
///
/// The only way a [`DynType`] is made, so every one that exists has bindings resolved to the
/// traits that declare them and belongs to a trait that passed [`ensure_dyn_compatible`].
/// `bindings` is taken in the order written; a name that resolves to nothing, or is given
/// twice, is rejected here.
pub fn resolve_trait_object(
    trait_: TraitInstance,
    bindings: Vec<(Ident, Type)>,
    context: Definitions<'_>,
    knowns: &Knowns,
    error_level: ErrorLevel,
) -> Result<DynType> {
    let traits = dyn_traits(&trait_, context, knowns, error_level)?;
    let mut resolved: Vec<(AssociatedTypeKey, Type)> = Vec::with_capacity(bindings.len());
    for (ident, value) in bindings {
        let key = resolve_binding(&traits, &ident, error_level)?;
        if resolved.iter().any(|(found, _)| *found == key) {
            return Err(Error::new(
                ErrorId::NotDynCompatible,
                &ident,
                format!("associated type `{ident}` is specified twice"),
                "duplicate binding",
                error_level,
            ));
        }
        resolved.push((key, value));
    }
    let dyn_ = DynType::new(trait_, resolved);
    ensure_dyn_compatible(&dyn_, context, knowns, error_level)?;
    Ok(dyn_)
}

/// Which trait's associated type a binding named `ident` fixes.
///
/// The principal trait wins over a supertrait that declares the same name, the way a method
/// of the same name would: that is what `dyn Tr2<A = u32>` writes when `Tr2: Tr` and both
/// declare `A`, and it leaves `Tr::A` unbound for [`ensure_dyn_compatible`] to report.
fn resolve_binding(
    traits: &[TraitInstance],
    ident: &Ident,
    error_level: ErrorLevel,
) -> Result<AssociatedTypeKey> {
    let mut matching_traits = traits.iter().filter(|trait_| {
        trait_
            .trait_()
            .item(ident)
            .is_ok_and(|item| item.kind.is_type())
    });
    let Some(first) = matching_traits.next() else {
        return Err(Error::new(
            ErrorId::AssociatedItemNotFound,
            ident,
            format!(
                "associated type `{ident}` is not declared by {} or any of its supertraits",
                traits[0].description_for_error()
            ),
            "no such associated type",
            error_level,
        ));
    };
    // The principal trait is `traits[0]`, so reaching it first settles the shadowing case.
    // Two supertraits declaring the name is a different matter: neither shadows the other,
    // and nothing in the syntax says which was meant.
    if first != &traits[0] && matching_traits.next().is_some() {
        return Err(Error::new(
            ErrorId::AmbiguousAssociatedItem,
            ident,
            format!(
                "associated type `{ident}` is declared by more than one supertrait of {}",
                traits[0].description_for_error()
            ),
            "ambiguous associated type",
            error_level,
        ));
    }
    Ok(AssociatedTypeKey::new(
        first.trait_().trait_path().clone(),
        ident.clone(),
    ))
}

/// Whether `method`, declared by `trait_`, can be called through a trait object.
///
/// `bindings` substitutes the associated types the trait object fixed, so that a signature
/// written in terms of `Self::Item` is judged on the type that `Item` was bound to --
/// which is why `dyn Iterator<Item = u8>` is a trait object and `dyn Iterator` is not.
///
/// The substitution is applied to the signature here rather than to the whole
/// [`TraitDefinition`](super::TraitDefinition) up front, which would read better but is not
/// sound: `FunctionDefinition::substitute_params` memoizes under
/// `(fn_scope_path, params, impl_params)`, and a mapping made only of projections leaves all
/// three unchanged -- so `dyn Tr<A = u32>` would be handed the signature cached for
/// `dyn Tr<A = u8>`.
pub fn method_dyn_compatibility(
    trait_: &TraitInstance,
    method: &MethodDefinition,
    bindings_substitution_context: SubstitutionContext<'_>,
) -> Result<DynCompatibility> {
    let self_type = Type::Parameter(trait_.trait_().self_param().clone());
    // Checked first: `where Self: Sized` excuses an item from every rule below, which is how
    // `Iterator::collect` coexists with `dyn Iterator`.
    if requires_sized_self(method, &self_type) {
        return Ok(DynCompatibility::ExcludedBySized);
    }
    let function = method.as_function();
    if !method.has_receiver_argument() {
        return Ok(DynCompatibility::Incompatible(
            "an associated function has no receiver to dispatch on; \
             add `where Self: Sized` to leave it out of the trait object",
        ));
    }
    // `&self` and `&mut self` are the receivers whose value is one word that a vtable call can
    // hand straight to the concrete method. The rest need the receiver itself to be rebuilt
    // around the erased type.
    match method.receiver_type() {
        Some(Type::Ref(receiver)) if *receiver.target() == self_type => {}
        _ => {
            return Ok(DynCompatibility::Incompatible(
                "only `&self` and `&mut self` receivers can be dispatched through a trait object",
            ));
        }
    }
    // Lifetime parameters make no difference to which function is called.
    let mut params = function.params().params().iter();
    if params.any(|param| !param.is_lifetime()) {
        return Ok(DynCompatibility::Incompatible(
            "a method with generic parameters of its own has no single function to dispatch to",
        ));
    }
    // `Self` anywhere else in the signature would have to be the erased type, which the caller
    // cannot name and the callee does not expect. The whole signature is substituted at once
    // rather than type by type, so every rule above and below sees the same thing.
    let fn_type = function
        .fn_type()
        .substitute_params(bindings_substitution_context)?;
    for type_ in fn_type.arguments()[1..]
        .iter()
        .chain([fn_type.return_type()])
    {
        if type_.all_inner_types().any(|inner| *inner == self_type) {
            return Ok(DynCompatibility::Incompatible(
                "`Self` cannot appear in the arguments or the return type of a dispatched method",
            ));
        }
    }
    Ok(DynCompatibility::Dispatchable)
}

/// Every trait this trait object implements by construction: its principal trait and the supertraits,
/// each with `Self` replaced by the trait object itself.
///
/// This is what a trait object contributes where [`Knowns::trait_impls`] is consulted: a
/// bound to verify, or a method to find.
pub fn dyn_trait_impls(
    dyn_: &DynType,
    context: Definitions<'_>,
    knowns: &Knowns,
    error_level: ErrorLevel,
) -> Result<Vec<TraitInstance>> {
    let self_type = Type::Dyn(dyn_.clone());
    // The list is elaborated with `Self` left as the trait's own parameter, so that one entry
    // serves every trait object over that trait. Here `Self` is this trait object, which is
    // what a supertrait like `Base<Self>` has to be read as.
    let mapping = ParamMapping::from_type_pair(
        Type::Parameter(dyn_.trait_().trait_().self_param().clone()),
        self_type,
    );
    let substitution = SubstitutionContext::new(context, &mapping, knowns, error_level);
    dyn_traits(dyn_.trait_(), context, knowns, error_level)?
        .iter()
        .map(|trait_| trait_.substitute_params(substitution))
        .collect()
}

/// What the trait object fixed, as a substitution: `<Self as Tr>::A` to the bound type.
///
/// `traits` is the list [`dyn_traits`] produced. A projection names the trait that *declares*
/// the associated type together with that trait's own arguments, so the key's path is looked
/// back up in `traits` to recover them.
pub fn dyn_binding_mapping(dyn_: &DynType, traits: &[TraitInstance]) -> Result<ParamMapping> {
    let mut mapping = ParamMapping::new();
    for (key, value) in dyn_.bindings() {
        let declaring_trait = traits
            .iter()
            .find(|trait_| trait_.trait_().trait_path() == key.trait_path())
            // `resolve_trait_object` took the key from this very list.
            .ok_or_else(|| {
                Error::new_spanless(
                    ErrorId::Internal,
                    format!("{key} is not declared by `{dyn_}`"),
                    ErrorLevel::Detailed,
                )
            })?;
        let self_type = Type::Parameter(declaring_trait.trait_().self_param().clone());
        mapping.insert_type_mapping(
            UnresolvedAssociatedType::new(self_type, declaring_trait.clone(), key.ident().clone())
                .into(),
            value.clone(),
        );
    }
    Ok(mapping)
}

/// Whether `method` is declared `where Self: Sized`.
fn requires_sized_self(method: &MethodDefinition, self_type: &Type) -> bool {
    method
        .as_function()
        .params()
        .bounds()
        .trait_impls(self_type)
        .iter()
        .any(|trait_| trait_.trait_().trait_path() == &WELL_KNOWN.traits.sized)
}

/// The traits whose items a `dyn Trait` carries: the principal trait, then its supertraits.
///
/// Deduplicated, and in a stable order -- the vtable layout assigns slots by walking this
/// list, and the unsizing site and the call site have to agree. The sizedness marker traits
/// are left out: they declare nothing.
pub fn dyn_traits(
    trait_: &TraitInstance,
    context: Definitions<'_>,
    knowns: &Knowns,
    error_level: ErrorLevel,
) -> Result<Arc<Vec<TraitInstance>>> {
    context
        .global_caches
        .dyn_traits
        .get_or_compute(trait_, error_level, || {
            // Kept for every way to write the lifetimes of the arguments.
            let trait_ = erase_regions_in_trait(trait_);
            compute_dyn_traits(&trait_, context, knowns, error_level).map(Arc::new)
        })
}

fn compute_dyn_traits(
    trait_: &TraitInstance,
    context: Definitions<'_>,
    knowns: &Knowns,
    error_level: ErrorLevel,
) -> Result<Vec<TraitInstance>> {
    let self_type = Type::Parameter(trait_.trait_().self_param().clone());
    // `TraitItem::bounds` is already transitively elaborated, so one call yields every
    // supertrait rather than just the directly declared ones.
    let supertraits = implied_bounds(context, &self_type, trait_, knowns, error_level)?;
    let mut output = vec![trait_.clone()];
    for supertrait in supertraits.trait_impls(&self_type) {
        if is_sizedness_marker(&supertrait) || output.contains(&supertrait) {
            continue;
        }
        output.push(supertrait);
    }
    Ok(output)
}

/// A trait that says how wide a pointer to the type is. It declares no items and is decided
/// from the shape of the type rather than from an impl, so a trait object ignores it.
fn is_sizedness_marker(trait_: &TraitInstance) -> bool {
    let path = trait_.trait_().trait_path();
    path == &WELL_KNOWN.traits.pointee_sized || path == &WELL_KNOWN.traits.meta_sized
}

/// Check that `dyn_` is a trait object type that rintr can build a vtable for.
///
/// Spanless: the errors are about the trait's declaration, and the caller attaches the span of
/// the `dyn Trait` that was written.
fn ensure_dyn_compatible(
    dyn_: &DynType,
    context: Definitions<'_>,
    knowns: &Knowns,
    error_level: ErrorLevel,
) -> Result<()> {
    context
        .global_caches
        .dyn_compatibility
        .get_or_compute(dyn_, error_level, || {
            check_dyn_compatible(dyn_, context, knowns, error_level)
        })
}

fn check_dyn_compatible(
    dyn_: &DynType,
    context: Definitions<'_>,
    knowns: &Knowns,
    error_level: ErrorLevel,
) -> Result<()> {
    let traits = dyn_traits(dyn_.trait_(), context, knowns, error_level)?;
    let bindings_mapping = dyn_binding_mapping(dyn_, &traits)?;
    let bindings_substitution_context =
        SubstitutionContext::new(context, &bindings_mapping, knowns, error_level);
    for trait_ in traits.iter() {
        if trait_.trait_().trait_path() == &WELL_KNOWN.traits.sized {
            return Err(incompatible(
                dyn_,
                "`Sized` as a supertrait",
                "a trait object has no size, so it cannot implement a trait that requires one",
                error_level,
            ));
        }
        let definition = trait_.definition(context, knowns, error_level)?;
        for item in definition.items() {
            match item {
                ImplItemDefinition::Method(method) => {
                    match method_dyn_compatibility(trait_, method, bindings_substitution_context)? {
                        DynCompatibility::Dispatchable | DynCompatibility::ExcludedBySized => {}
                        DynCompatibility::Incompatible(reason) => {
                            return Err(incompatible(
                                dyn_,
                                &format!("method `{}`", method.ident()),
                                reason,
                                error_level,
                            ));
                        }
                    }
                }
                // A trait object would have to carry the value, and nothing in the vtable
                // layout holds one.
                ImplItemDefinition::Const(const_) => {
                    return Err(incompatible(
                        dyn_,
                        &format!("associated const `{}`", const_.ident()),
                        "an associated const cannot be reached through a trait object",
                        error_level,
                    ));
                }
                ImplItemDefinition::Type(type_) => {
                    // A generic associated type has no single value a binding could name.
                    if !type_.params().params().is_empty() {
                        return Err(unsupported_spanless(
                            "generic associated type in a trait object",
                            error_level,
                        ));
                    }
                    let key = AssociatedTypeKey::new(
                        trait_.trait_().trait_path().clone(),
                        type_.ident().clone(),
                    );
                    // Asked for this trait's own associated type rather than for the name
                    // alone, so a binding that went to a shadowing trait does not answer for
                    // the one it shadowed.
                    if dyn_.binding(&key).is_none() {
                        return Err(Error::new_spanless_with_secondary(
                            ErrorId::NotDynCompatible,
                            format!(
                                "the value of the associated type {key} must be specified, \
                                 as in `dyn {}<{} = ...>`",
                                key.trait_path(),
                                key.ident(),
                            ),
                            "associated type not specified",
                            error_level,
                        ));
                    }
                }
            }
        }
    }
    Ok(())
}

fn incompatible(dyn_: &DynType, what: &str, reason: &str, error_level: ErrorLevel) -> Error {
    Error::new_spanless_with_secondary(
        ErrorId::NotDynCompatible,
        format!(
            "{} cannot be made into a trait object because of {what}",
            dyn_.trait_().description_for_error(),
        ),
        reason,
        error_level,
    )
}
