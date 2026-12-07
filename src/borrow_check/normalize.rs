//! Turning the types that are written somewhere into the checker's, and working out the
//! associated types in them.
//!
//! `<X as Trait>::Name` says nothing about lifetimes as it stands. What it is follows from
//! `X`: the rest of the interpreter says which type that is, and the `impl` it was read from
//! says where the lifetimes of that type come from. The header of the `impl` is laid over
//! `X`, which gives every lifetime and every type parameter of the `impl` the region or the
//! type it stands for, and the type the `impl` declares for the name is read with those.
//!
//! An associated type that nothing decides -- that of a type parameter with no bound that
//! says what it is -- stays as it is, and is only ever the same as itself.

use {
    crate::{
        ErrorLevel, Result, bail,
        borrow_check::{
            adt::adt_parts,
            places::PlaceTypes,
            regions::{Instantiate, Written, erase, regions_in},
            unsupported,
        },
        definitions::{ParamMapping, ParameterValue, SubstitutionContext, TraitInstance},
        infer::TryTypeMap,
        packages::TraitRequest,
        type_::{
            AssociatedTypeKey, Region, RegionVid, Type, TypeParameter, UnresolvedAssociatedType,
        },
        well_known::WELL_KNOWN,
    },
    std::{collections::HashMap, mem},
};

/// How many associated types deep a type is worked out. One that goes on for longer than
/// this is taken to go on forever.
const MAX_DEPTH: usize = 64;

impl PlaceTypes<'_> {
    /// The region that stands for a lifetime the body cannot choose, made on first use.
    /// `None` for a region that is not such a lifetime.
    pub fn universal_vid(&self, region: &Region) -> Option<RegionVid> {
        match region {
            Region::Erased | Region::ObjectDefault | Region::Var(_) => None,
            _ => Some(
                *self
                    .universal
                    .borrow_mut()
                    .entry(region.clone())
                    .or_insert_with(|| self.vids.fresh()),
            ),
        }
    }

    /// A type of the signature of the body, or one that is written where the body is
    /// declared, as the checker has it: every lifetime it names is one the body cannot
    /// choose.
    pub fn given(&self, type_: &Type) -> Result<Type> {
        let arguments = HashMap::new();
        let mut named = self.universal.borrow_mut();
        Instantiate::new(&self.vids, &self.adts, &mut named, &arguments).try_map_type(type_)
    }

    /// A type that is written in the body, as the checker has it: see [`Written`].
    pub fn written(&self, type_: &Type) -> Result<Type> {
        Written {
            vids: &self.vids,
            adts: &self.adts,
            named: &mut self.universal.borrow_mut(),
            scope_path: self.scope_path,
        }
        .try_map_type(type_)
    }

    /// A lifetime that is written in the body, as the checker has it: see [`Written`].
    pub fn written_region(&self, region: &Region) -> Result<Region> {
        Written {
            vids: &self.vids,
            adts: &self.adts,
            named: &mut self.universal.borrow_mut(),
            scope_path: self.scope_path,
        }
        .try_map_region(region)
    }

    /// `type_`, one of the checker's, with every associated type in it that can be worked
    /// out replaced by what it is.
    pub fn normalize(&self, type_: &Type) -> Result<Type> {
        Normalize {
            types: self,
            depth: 0,
        }
        .try_map_type(type_)
    }

    /// Take note that an `impl` is used for a type that has `regions` where the `impl` is
    /// written for `'static`.
    fn require_static(&self, regions: Vec<RegionVid>) {
        let regions = regions
            .into_iter()
            .filter(|region| *region != self.static_region);
        self.required_static.borrow_mut().extend(regions);
    }

    /// The regions that an `impl` was used for since this was last asked, each of which
    /// has to be `'static` where the `impl` is used: the `impl` is written for a type with
    /// `'static` in that place.
    pub fn take_required_static(&self) -> Vec<RegionVid> {
        mem::take(&mut self.required_static.borrow_mut())
    }

    /// `trait_` as it is for `self_type`, one of the checker's types, where a method the
    /// trait declares is used on that type: with the lifetimes that the type, a bound in
    /// scope or an `impl` gives the arguments of the trait. `None` if nothing is found
    /// that says so, or more than one thing is.
    pub fn used_trait(
        &self,
        self_type: &Type,
        trait_: &TraitInstance,
    ) -> Result<Option<TraitInstance>> {
        let path = trait_.trait_().trait_path();
        // A trait object says what the arguments of its trait are.
        if let Type::Dyn(object) = self_type {
            let said = object.trait_();
            return Ok((said.trait_().trait_path() == path).then(|| said.clone()));
        }
        // A bound in scope says so in the lifetimes of the body.
        let known = self.knowns.trait_impls(&erase(self_type));
        let mut known = known
            .iter()
            .filter(|known| known.trait_().trait_path() == path);
        match (known.next(), known.next()) {
            (Some(known), None) => {
                let arguments = HashMap::new();
                let mut named = self.universal.borrow_mut();
                let known = Instantiate::new(&self.vids, &self.adts, &mut named, &arguments)
                    .try_map_trait(known)?;
                Ok(Some(known))
            }
            (Some(_), Some(_)) => Ok(None),
            (None, _) => self.implemented(self_type, trait_),
        }
    }

    /// `trait_` as `self_type` implements it by an `impl`: with the arguments the `impl`
    /// gives the trait, in the lifetimes of `self_type`. `None` if no `impl` is found that
    /// says so.
    pub fn implemented(
        &self,
        self_type: &Type,
        trait_: &TraitInstance,
    ) -> Result<Option<TraitInstance>> {
        let erased = trait_.params().iter().map(|value| match value {
            ParameterValue::Region(_) => ParameterValue::region(Region::Erased),
            ParameterValue::Type(type_) => ParameterValue::Type(erase(type_)),
            ParameterValue::Const(value) => ParameterValue::Const(value.clone()),
        });
        let erased = TraitInstance::new(trait_.trait_().clone(), erased.collect());
        let definitions = self.adts.definitions();
        let level = ErrorLevel::Detailed;
        let found = definitions.find_trait_impl(
            &erase(self_type),
            TraitRequest::Instance(&erased),
            self.knowns,
            level,
        )?;
        let Some(found) = found else {
            return Ok(None);
        };
        let generic = found.generic(definitions, level)?;
        let mut header = Header {
            named: HashMap::from([(Region::Static, self.static_region)]),
            arguments: HashMap::new(),
            statics: Vec::new(),
        };
        if !header.lay_over(generic.type_(), self_type) {
            return Ok(None);
        }
        self.require_static(header.statics);
        let implemented =
            Instantiate::new(&self.vids, &self.adts, &mut header.named, &header.arguments)
                .try_map_trait(generic.trait_instance())?;
        Ok(Some(implemented))
    }

    /// What `projection` is, whose own parts are worked out already.
    fn project_associated(
        &self,
        projection: &UnresolvedAssociatedType,
        depth: usize,
    ) -> Result<Type> {
        let opaque = Type::from(projection.clone());
        if depth > MAX_DEPTH {
            bail!(
                ErrorLevel::Detailed,
                "borrow check did not come to an end working out `{opaque}`"
            );
        }
        let again = |type_: &Type| {
            Normalize {
                types: self,
                depth: depth + 1,
            }
            .try_map_type(type_)
        };
        let self_type = projection.self_type();
        let is_output = projection.trait_().trait_().trait_path() == &WELL_KNOWN.traits.fn_once
            && projection.ident() == "Output";
        // A trait object says what its associated types are where it is written.
        if let Type::Dyn(dyn_) = self_type {
            let key = AssociatedTypeKey::new(
                projection.trait_().trait_().trait_path().clone(),
                projection.ident().clone(),
            );
            if let Some(value) = dyn_.binding(&key) {
                return Ok(value.clone());
            }
        }
        // What a function pointer returns is in its type, and so is what a closure does.
        if is_output && let Type::Fn(function) = self_type {
            return Ok(function.return_type().clone());
        }
        if is_output
            && let Some(returned) =
                self.adts
                    .closure_return(&self.vids, self.static_region, self_type)?
        {
            return again(&returned);
        }

        // Which type it is, lifetimes aside, is for the rest of the interpreter to say.
        // It is asked without the regions, which mean nothing to it.
        let erased = erase(&opaque);
        let Type::AssociatedType(erased_projection) = &erased else {
            bail!(
                ErrorLevel::Detailed,
                "borrow check lost the associated type `{opaque}`"
            );
        };
        let definitions = self.adts.definitions();
        let mapping = ParamMapping::new();
        let level = ErrorLevel::Detailed;
        let context = SubstitutionContext::new(definitions, &mapping, self.knowns, level);
        let resolved = erased_projection.substitute_params(context)?;
        let is_decided = resolved != erased;
        let resolved = self.vids.renumber(&self.adts, &resolved)?;
        if is_decided && regions_in(&resolved).is_empty() {
            return again(&resolved);
        }

        // A bound that is written around the body says what it is, in the lifetimes that
        // are in scope there. Where the trait holds by such a bound, only the bound is
        // asked, as the rest of the interpreter does.
        let bound_value = self.knowns.associated_type_value(erased_projection);
        let is_assumed = self
            .knowns
            .assumes(erased_projection.self_type(), erased_projection.trait_());
        let is_by_bound = self_type.is_parameter() || self_type.is_associated_type() || is_assumed;
        if is_by_bound && let Some(value) = bound_value {
            return again(&self.written(value)?);
        }
        if is_assumed {
            // The bound does not say what it is, and nothing else may.
            return Ok(opaque);
        }

        // Otherwise an `impl` says it, in terms of its own lifetimes and parameters.
        let found = definitions.find_trait_impl(
            &erase(self_type),
            TraitRequest::Instance(erased_projection.trait_()),
            self.knowns,
            level,
        )?;
        if let Some(found) = found {
            let generic = found.generic(definitions, level)?;
            let declared = generic
                .item(projection.ident())
                .ok()
                .and_then(|item| item.as_type())
                .filter(|item| item.params().params().is_empty())
                .and_then(|item| item.type_());
            let mut header = Header {
                named: HashMap::from([(Region::Static, self.static_region)]),
                arguments: HashMap::new(),
                statics: Vec::new(),
            };
            if let Some(declared) = declared
                && header.lay_over(generic.type_(), self_type)
                && header.lay_trait_over(generic.trait_instance(), projection.trait_())
                && header.names_all_of(declared)
            {
                self.require_static(mem::take(&mut header.statics));
                let value =
                    Instantiate::new(&self.vids, &self.adts, &mut header.named, &header.arguments)
                        .try_map_type(declared)?;
                // An `impl` for every type can say that the associated type is itself.
                if value == opaque {
                    return Ok(opaque);
                }
                return again(&value);
            }
        }
        if let Some(value) = bound_value {
            return again(&self.written(value)?);
        }
        if !is_decided {
            // Nothing decides it here.
            return Ok(opaque);
        }
        // It is known which type this is, and not where its lifetimes come from. With
        // regions of its own, what it borrows would be lost.
        Err(unsupported(format_args!(
            "the associated type `{opaque}`, which is `{resolved}` with lifetimes that \
             cannot be told"
        )))
    }
}

struct Normalize<'a, 'b> {
    types: &'a PlaceTypes<'b>,
    depth: usize,
}

impl TryTypeMap for Normalize<'_, '_> {
    type Error = crate::Error;

    fn try_map_type(&mut self, type_: &Type) -> Result<Type> {
        match type_ {
            Type::AssociatedType(projection) => {
                // Inside out: what the type is of decides what it is.
                let projection = self.try_map_projection(projection)?;
                self.types.project_associated(&projection, self.depth)
            }
            _ => self.try_map_parts(type_),
        }
    }
}

/// What the lifetimes and the type parameters of an `impl` stand for, found by laying the
/// types of its header over the types it is used for.
struct Header {
    named: HashMap<Region, RegionVid>,
    arguments: HashMap<TypeParameter, Type>,
    /// The regions that stand where the header says `'static`.
    statics: Vec<RegionVid>,
}

impl Header {
    /// Lay `pattern`, a type written in the header, over `actual`, one of the checker's.
    /// Returns whether that says what everything in `pattern` stands for, and nothing
    /// twice in two ways.
    fn lay_over(&mut self, pattern: &Type, actual: &Type) -> bool {
        match (pattern, actual) {
            (Type::Parameter(parameter), _) => match self.arguments.get(parameter) {
                // The two uses would have to be made the same, which is more than laying
                // one type over another can do.
                Some(known) => known == actual && regions_in(known) == regions_in(actual),
                None => {
                    self.arguments.insert(parameter.clone(), actual.clone());
                    true
                }
            },
            (Type::Ref(pattern), Type::Ref(actual)) => {
                pattern.is_mutable() == actual.is_mutable()
                    && self.lay_region_over(pattern.region(), actual.region())
                    && self.lay_over(pattern.target(), actual.target())
            }
            (Type::Pointer(pattern), Type::Pointer(actual)) => {
                pattern.is_mutable() == actual.is_mutable()
                    && self.lay_over(pattern.target(), actual.target())
            }
            (Type::Tuple(pattern), Type::Tuple(actual)) => {
                self.lay_all_over(pattern.fields(), actual.fields())
            }
            (Type::Array(pattern), Type::Array(actual)) => {
                self.lay_over(pattern.item(), actual.item())
            }
            (Type::Slice(pattern), Type::Slice(actual)) => {
                self.lay_over(pattern.item(), actual.item())
            }
            (Type::Fn(pattern), Type::Fn(actual)) => {
                self.lay_all_over(pattern.arguments(), actual.arguments())
                    && self.lay_over(pattern.return_type(), actual.return_type())
            }
            (Type::Dyn(pattern), Type::Dyn(actual)) => {
                self.lay_region_over(pattern.region(), actual.region())
                    && self.lay_trait_over(pattern.trait_(), actual.trait_())
                    && self.lay_all_over(pattern.binding_values(), actual.binding_values())
            }
            (
                Type::Struct(_) | Type::Enum(_) | Type::Union(_),
                Type::Struct(_) | Type::Enum(_) | Type::Union(_),
            ) => {
                let (Some(pattern), Some(actual)) = (adt_parts(pattern), adt_parts(actual)) else {
                    return false;
                };
                // An `impl` cannot name the type of a closure, so neither has captures.
                let (pattern_path, pattern_values, _) = pattern;
                let (actual_path, actual_values, _) = actual;
                pattern_path == actual_path && self.lay_values_over(pattern_values, actual_values)
            }
            // Nothing in these is taken apart: they have to be the same type, and to hold
            // no lifetime that would go unseen.
            _ => pattern == actual && regions_in(actual).is_empty(),
        }
    }

    fn lay_all_over(&mut self, patterns: &[Type], actuals: &[Type]) -> bool {
        patterns.len() == actuals.len()
            && patterns
                .iter()
                .zip(actuals)
                .all(|(pattern, actual)| self.lay_over(pattern, actual))
    }

    fn lay_values_over(&mut self, patterns: &[ParameterValue], actuals: &[ParameterValue]) -> bool {
        patterns.len() == actuals.len()
            && patterns
                .iter()
                .zip(actuals)
                .all(|(pattern, actual)| match (pattern, actual) {
                    (ParameterValue::Type(pattern), ParameterValue::Type(actual)) => {
                        self.lay_over(pattern, actual)
                    }
                    (ParameterValue::Region(pattern), ParameterValue::Region(actual)) => {
                        self.lay_region_over(pattern.region(), actual.region())
                    }
                    (ParameterValue::Const(_), ParameterValue::Const(_)) => true,
                    _ => false,
                })
    }

    fn lay_trait_over(&mut self, pattern: &TraitInstance, actual: &TraitInstance) -> bool {
        pattern.trait_().trait_path() == actual.trait_().trait_path()
            && self.lay_values_over(pattern.params(), actual.params())
    }

    fn lay_region_over(&mut self, pattern: &Region, actual: &Region) -> bool {
        let Region::Var(actual) = actual else {
            return false;
        };
        match pattern {
            // Which `impl` it is was decided without looking at lifetimes. One for a type
            // with `'static` in it only applies if the lifetime is that, which whoever
            // uses the `impl` is held to.
            Region::Static => {
                self.statics.push(*actual);
                true
            }
            // A lifetime that is left out cannot be named in the `impl`.
            Region::Erased | Region::ObjectDefault => true,
            Region::Var(_) => false,
            Region::Param(_) | Region::Anon(_) | Region::Bound(_) => {
                match self.named.get(pattern) {
                    Some(known) => known == actual,
                    None => {
                        self.named.insert(pattern.clone(), *actual);
                        true
                    }
                }
            }
        }
    }

    /// Whether every lifetime that `type_`, which is written in the `impl`, names is one
    /// the header said something about.
    fn names_all_of(&self, type_: &Type) -> bool {
        let is_known = |region: &Region| match region {
            Region::Erased | Region::ObjectDefault => true,
            region => self.named.contains_key(region),
        };
        type_.all_inner_types().all(|inner| match inner {
            Type::Ref(reference) => is_known(reference.region()),
            Type::Dyn(dyn_) => is_known(dyn_.region()),
            _ => match adt_parts(inner) {
                Some((_, _, regions)) => regions.iter().all(is_known),
                None => true,
            },
        })
    }
}
