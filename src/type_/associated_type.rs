use {
    crate::{
        PackageId,
        definitions::{SubstitutionContext, TraitInstance},
        error::{Context, ErrorLevel, Result},
        packages::TraitRequest,
        type_::{AssociatedTypeKey, ClosureType, Type},
        well_known::WELL_KNOWN,
    },
    serde::{Deserialize, Serialize},
    std::fmt::Display,
    syn::Ident,
};

// TODO: remove
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct UnresolvedAssociatedType {
    self_type: Box<Type>,
    trait_: TraitInstance,
    ident: Ident,
}

impl UnresolvedAssociatedType {
    pub fn new(self_type: Type, trait_: TraitInstance, ident: Ident) -> Self {
        Self {
            self_type: Box::new(self_type),
            trait_,
            ident,
        }
    }

    pub fn description_for_error(&self) -> String {
        format!("associated type `{}`", self)
    }

    pub fn owner_package(&self) -> &PackageId {
        self.self_type.owner_package()
    }

    fn promote(&self, context: SubstitutionContext<'_>) -> Result<Type> {
        // A trait object fixed its associated types when it was written, and there is no
        // `impl Tr for dyn Tr` to read them off. The projection names the trait that declares
        // the associated type, which is what the binding is keyed on.
        if let Type::Dyn(dyn_) = &*self.self_type {
            let key = AssociatedTypeKey::new(
                self.trait_.trait_().trait_path().clone(),
                self.ident.clone(),
            );
            if let Some(value) = dyn_.binding(&key) {
                return Ok(value.clone());
            }
        }
        // A function pointer has no `impl FnOnce` to look at -- `verify_bound` decides those
        // bounds from the shape of the type -- so its `Output` is read off the type itself.
        if self.trait_.trait_().trait_path() == &WELL_KNOWN.traits.fn_once
            && self.ident == "Output"
            && let Type::Fn(type_) = &*self.self_type
        {
            return Ok(type_.return_type().clone());
        }
        if self.trait_.trait_().trait_path() == &WELL_KNOWN.traits.fn_once
            && self.ident == "Output"
            && let Type::Struct(type_) = &*self.self_type
            && type_.is_closure()
        {
            let resolved_closures = context
                .definitions
                .package_caches(type_.struct_scope_path().package_id())?
                .resolved_closures
                .lock();
            let resolved_closure = resolved_closures
                .get(&ClosureType::new(type_.struct_scope_path().clone()))
                .context(context.error_level, "unresolved closure")?;
            let return_type = resolved_closure.fn_once.fn_type().return_type().clone();
            // The registry holds the closure generically, and a closure in a generic item
            // can return one of that item's parameters, so the final output type
            // is the result of the substitution.
            let mapping = resolved_closure
                .struct_definition
                .params()
                .create_mapping(type_.params())?;
            drop(resolved_closures);
            return return_type.substitute_params(SubstitutionContext {
                mapping: &mapping,
                ..context
            });
        }
        let impl_ = context
            .definitions
            .trait_impl(
                &self.self_type,
                TraitRequest::Instance(&self.trait_),
                context.knowns,
                context.error_level,
            )
            .map_err(|err| {
                err.with_first_message(
                    format!(
                        "cannot resolve associated type: \
                        missing `impl {} for {}`",
                        self.trait_, self.self_type,
                    ),
                    Some("missing trait implementation".into()),
                )
            })?;
        let resolved = impl_
            .item(&self.ident)?
            .as_type()
            .context(
                context.error_level,
                "item type mismatch: expected associated type",
            )?
            .type_()
            .context(context.error_level, "missing associated item type in impl")?
            .clone();
        Ok(resolved)
    }

    /// Substitute the self type and the trait, leaving the projection a projection.
    ///
    /// The left side of an equality constraint must not be resolved: resolving it is the
    /// answer that constraint supplies, and rewriting it to its value would delete the
    /// entry, because `Knowns::substitute_params` runs on every instantiation entered.
    /// This deliberately skips the whole-projection mapping lookup for the same reason.
    pub fn substitute_params_only(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        Ok(Self::new(
            self.self_type.substitute_params(context)?,
            self.trait_.substitute_params(context)?,
            self.ident.clone(),
        ))
    }

    /// What this projection resolves to on its own, or `None` while nothing can decide it.
    ///
    /// Applies no mapping and consults no equality constraint -- it is what an equality
    /// constraint is checked *against*. A failed promotion means undecidable, not wrong: a
    /// closure that is not in `resolved_closures` yet is the ordinary case, and whether the
    /// impl exists at all is the trait requirement's business rather than this one's.
    pub fn resolved_value(&self, context: SubstitutionContext<'_>) -> Option<Type> {
        if self.self_type.has_real_params_or_associated_types()
            || self.self_type.is_inference_variable()
        {
            return None;
        }
        self.promote(SubstitutionContext {
            error_level: ErrorLevel::Minimal,
            ..context
        })
        .ok()
    }

    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Type> {
        let new_self_type = self.self_type.substitute_params(context)?;
        let new_trait = self.trait_.substitute_params(context)?;
        let new_type = Type::from(Self::new(new_self_type, new_trait, self.ident.clone()));
        // `Type::substitute_params` consulted the mapping before the components were
        // substituted, so a projection written in the caller's terms could not be found
        // there. Look again now that it is written in ours: this is how an answer reaches a
        // context whose knowns were replaced by those of the item being substituted, which
        // is what `FunctionDefinition::substitute_params_inner` does to every `Fn::call`.
        if let Some(mapped) = context.mapping.types().get(&new_type) {
            return Ok(mapped.clone());
        }
        let Type::AssociatedType(new_associated_type) = &new_type else {
            unreachable!("constructed above");
        };
        // Promoting a projection whose self type is *nothing but* a parameter, another
        // projection or an inference variable could recurse forever: a blanket
        // `impl<T> Trait for T` matches it, and the associated type that impl declares in
        // terms of `T` only asks the same question again. One of those *inside* the self
        // type is fine -- the shape around it already picks the impl out, so
        // `<Enumerate<I> as Iterator>::Item` resolves to `(usize, <I as Iterator>::Item)`
        // and asks a smaller question, and an inference variable gets pinned down by being
        // promoted. Should the impl turn out not to be selectable after all, the `Err`
        // branch below puts the projection back.
        if new_associated_type.self_type.is_parameter()
            || new_associated_type.self_type.is_associated_type()
            || new_associated_type.self_type.is_inference_variable()
        {
            // In generic context (e.g. `T: Iterator<Item = u8>`) no concrete impl can be chosen,
            // but the equality constraint provides the value of the associated type.
            // Not re-substituted -- the value was substituted along with the
            // knowns, and re-substituting would recurse on `T: Iterator<Item = T::Item>`.
            if let Some(value) = context.knowns.associated_type_value(new_associated_type) {
                return Ok(value.clone());
            }
            return Ok(new_type);
        }
        // Where the trait is assumed to hold based on a written bound,
        // only that bound provides usable information.
        // An `impl` that would apply as well has bounds of its
        // own, which nothing says hold here. Inside
        // `impl<T, I> Index<I> for [T; N] where [T]: Index<I>`, the type
        // `<[T] as Index<I>>::Output` is not `<I as SliceIndex<[T]>>::Output`.
        if context
            .knowns
            .assumes(&new_associated_type.self_type, &new_associated_type.trait_)
        {
            if let Some(value) = context.knowns.associated_type_value(new_associated_type) {
                return Ok(value.clone());
            }
            return Ok(new_type);
        }
        match new_associated_type.promote(context) {
            Ok(type_) => Ok(type_),
            Err(err) => {
                // An open trait argument is as undecided as a generic self type: inference
                // picks the impl later -- `S.m(1u16)` with `impl Tr<u8> for S` and
                // `impl Tr<u16> for S` returns `<S as Tr<_>>::Output` until the argument
                // settles `_`.
                if new_associated_type.trait_.has_unknowns() {
                    return Ok(new_type);
                }
                if new_associated_type.self_type.has_params() {
                    if let Some(value) = context.knowns.associated_type_value(new_associated_type) {
                        return Ok(value.clone());
                    }
                    Ok(new_type)
                } else {
                    Err(err)
                }
            }
        }
    }

    pub fn self_type(&self) -> &Type {
        &self.self_type
    }

    pub fn trait_(&self) -> &TraitInstance {
        &self.trait_
    }

    pub fn ident(&self) -> &Ident {
        &self.ident
    }
}

impl Display for UnresolvedAssociatedType {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "<{} as {}>::{}", self.self_type, self.trait_, self.ident)
    }
}
