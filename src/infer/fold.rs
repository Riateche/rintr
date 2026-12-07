use {
    crate::{
        definitions::{ConstParameterValue, ParamMapping, ParameterValue, TraitInstance},
        type_::{
            ArrayType, DynType, EnumType, FnType, PointerType, RefType, Region, StructType,
            TupleType, Type, UnionType, UnresolvedAssociatedType,
        },
    },
    std::convert::Infallible,
};

/// A rewrite of types that goes through a type part by part.
///
/// An implementation says what becomes of a type in [`Self::map_type`], and calls
/// [`Self::map_parts`] from there for a type it has nothing to say about itself, which
/// sends each part of that type through `map_type` in turn.
///
/// What a rewrite can say something about is types, consts and regions. The other methods
/// only take a type apart, which [`TryTypeMap`] does for both traits, and are not meant to
/// be implemented.
pub trait TypeMap {
    fn map_type(&mut self, type_: &Type) -> Type;

    fn map_const(&mut self, value: &ConstParameterValue) -> ConstParameterValue {
        value.clone()
    }

    /// What becomes of the region of a reference or a trait object, or of a lifetime
    /// argument.
    fn map_region(&mut self, region: &Region) -> Region {
        region.clone()
    }

    fn map_value(&mut self, value: &ParameterValue) -> ParameterValue {
        infallible(Infallibly(self).try_map_value(value))
    }

    fn map_trait(&mut self, trait_: &TraitInstance) -> TraitInstance {
        infallible(Infallibly(self).try_map_trait(trait_))
    }

    fn map_projection(
        &mut self,
        projection: &UnresolvedAssociatedType,
    ) -> UnresolvedAssociatedType {
        infallible(Infallibly(self).try_map_projection(projection))
    }

    /// `type_` rebuilt from its parts, each of them mapped. A type without parts is
    /// returned as it is.
    fn map_parts(&mut self, type_: &Type) -> Type {
        infallible(Infallibly(self).try_map_parts(type_))
    }
}

/// Whether the lifetime is written: it is not erased.
fn is_kept(region: &Region) -> bool {
    !matches!(region, Region::Erased | Region::ObjectDefault)
}

/// Whether a lifetime is written anywhere in `values`: as one of them, or in a type among
/// them.
pub fn values_have_regions(values: &[ParameterValue]) -> bool {
    values.iter().any(|value| match value {
        ParameterValue::Region(region) => is_kept(region.region()),
        ParameterValue::Type(type_) => has_regions(type_),
        ParameterValue::Const(_) => false,
    })
}

/// `values` with every lifetime erased.
pub fn erase_regions_in_values(values: &[ParameterValue]) -> Vec<ParameterValue> {
    values
        .iter()
        .map(|value| EraseRegions.map_value(value))
        .collect()
}

/// `trait_` with every lifetime in its arguments erased.
pub fn erase_regions_in_trait(trait_: &TraitInstance) -> TraitInstance {
    if !values_have_regions(trait_.params()) {
        return trait_.clone();
    }
    EraseRegions.map_trait(trait_)
}

/// Whether a lifetime is written anywhere in `type_`: one that is not erased.
pub fn has_regions(type_: &Type) -> bool {
    let has_kept = |values: &[ParameterValue]| {
        values
            .iter()
            .filter_map(ParameterValue::as_region)
            .any(is_kept)
    };
    type_.all_inner_types().any(|inner| match inner {
        Type::Ref(reference) => is_kept(reference.region()),
        Type::Dyn(dyn_) => is_kept(dyn_.region()),
        Type::Struct(struct_) => {
            struct_.capture_regions().iter().any(is_kept) || has_kept(struct_.params())
        }
        Type::Enum(enum_) => has_kept(enum_.params()),
        Type::Union(union_) => has_kept(union_.params()),
        _ => false,
    })
}

/// `type_` with every lifetime erased.
pub fn erase_regions(type_: &Type) -> Type {
    if !has_regions(type_) {
        return type_.clone();
    }
    EraseRegions.map_type(type_)
}

struct EraseRegions;

impl TypeMap for EraseRegions {
    fn map_type(&mut self, type_: &Type) -> Type {
        self.map_parts(type_)
    }

    fn map_region(&mut self, _region: &Region) -> Region {
        Region::Erased
    }
}

/// A [`TypeMap`] seen as a [`TryTypeMap`] that never fails.
struct Infallibly<'a, M: ?Sized>(&'a mut M);

impl<M: TypeMap + ?Sized> TryTypeMap for Infallibly<'_, M> {
    type Error = Infallible;

    fn try_map_type(&mut self, type_: &Type) -> Result<Type, Infallible> {
        Ok(self.0.map_type(type_))
    }

    fn try_map_const(
        &mut self,
        value: &ConstParameterValue,
    ) -> Result<ConstParameterValue, Infallible> {
        Ok(self.0.map_const(value))
    }

    fn try_map_region(&mut self, region: &Region) -> Result<Region, Infallible> {
        Ok(self.0.map_region(region))
    }
}

fn infallible<T>(result: Result<T, Infallible>) -> T {
    match result {
        Ok(value) => value,
        Err(never) => match never {},
    }
}

/// A [`TypeMap`] that can fail: the first part of a type that cannot be mapped ends the
/// rewrite with its error.
///
/// As with [`TypeMap`], an implementation says what becomes of a type in
/// [`Self::try_map_type`], and calls [`Self::try_map_parts`] from there for a type it has
/// nothing to say about itself.
pub trait TryTypeMap {
    type Error;

    fn try_map_type(&mut self, type_: &Type) -> Result<Type, Self::Error>;

    fn try_map_const(
        &mut self,
        value: &ConstParameterValue,
    ) -> Result<ConstParameterValue, Self::Error> {
        Ok(value.clone())
    }

    /// What becomes of the region of a reference or a trait object, or of a lifetime
    /// argument.
    fn try_map_region(&mut self, region: &Region) -> Result<Region, Self::Error> {
        Ok(region.clone())
    }

    fn try_map_regions(&mut self, regions: &[Region]) -> Result<Vec<Region>, Self::Error> {
        regions
            .iter()
            .map(|region| self.try_map_region(region))
            .collect()
    }

    fn try_map_value(&mut self, value: &ParameterValue) -> Result<ParameterValue, Self::Error> {
        Ok(match value {
            ParameterValue::Region(region) => {
                ParameterValue::region(self.try_map_region(region.region())?)
            }
            ParameterValue::Type(type_) => ParameterValue::Type(self.try_map_type(type_)?),
            ParameterValue::Const(value) => ParameterValue::Const(self.try_map_const(value)?),
        })
    }

    fn try_map_values(
        &mut self,
        values: &[ParameterValue],
    ) -> Result<Vec<ParameterValue>, Self::Error> {
        values
            .iter()
            .map(|value| self.try_map_value(value))
            .collect()
    }

    fn try_map_types(&mut self, types: &[Type]) -> Result<Vec<Type>, Self::Error> {
        types.iter().map(|type_| self.try_map_type(type_)).collect()
    }

    fn try_map_trait(&mut self, trait_: &TraitInstance) -> Result<TraitInstance, Self::Error> {
        Ok(TraitInstance::new(
            trait_.trait_().clone(),
            self.try_map_values(trait_.params())?,
        ))
    }

    fn try_map_projection(
        &mut self,
        projection: &UnresolvedAssociatedType,
    ) -> Result<UnresolvedAssociatedType, Self::Error> {
        Ok(UnresolvedAssociatedType::new(
            self.try_map_type(projection.self_type())?,
            self.try_map_trait(projection.trait_())?,
            projection.ident().clone(),
        ))
    }

    /// `type_` rebuilt from its parts, each of them mapped. A type without parts is
    /// returned as it is.
    fn try_map_parts(&mut self, type_: &Type) -> Result<Type, Self::Error> {
        Ok(match type_ {
            Type::Numeric(_)
            | Type::Str
            | Type::Never
            | Type::Parameter(_)
            | Type::Infer
            | Type::Unknown(_)
            | Type::Closure(_) => type_.clone(),
            Type::Slice(slice) => Type::new_slice(self.try_map_type(slice.item())?),
            Type::Array(array) => ArrayType::new(
                self.try_map_type(array.item())?,
                self.try_map_const(array.length())?,
            )
            .into(),
            Type::Tuple(tuple) => TupleType::new(self.try_map_types(tuple.fields())?).into(),
            Type::Enum(enum_) => EnumType::new(
                enum_.enum_scope_path().clone(),
                self.try_map_values(enum_.params())?,
            )
            .into(),
            Type::Struct(struct_) => {
                let capture_regions = self.try_map_regions(struct_.capture_regions())?;
                StructType::new(
                    struct_.struct_scope_path().clone(),
                    self.try_map_values(struct_.params())?,
                )
                .with_capture_regions(capture_regions)
                .into()
            }
            Type::Union(union_) => UnionType::new(
                union_.union_scope_path().clone(),
                self.try_map_values(union_.params())?,
            )
            .into(),
            Type::Fn(fn_) => FnType::new(
                self.try_map_types(fn_.arguments())?,
                self.try_map_type(fn_.return_type())?,
            )
            .with_unsafe(fn_.is_unsafe())
            .into(),
            Type::Ref(ref_) => {
                // Before the target: regions are met in the order they are written.
                let region = self.try_map_region(ref_.region())?;
                RefType::new(self.try_map_type(ref_.target())?, ref_.is_mutable())
                    .with_region(region)
                    .into()
            }
            Type::Pointer(pointer) => {
                PointerType::new(self.try_map_type(pointer.target())?, pointer.is_mutable()).into()
            }
            Type::Dyn(dyn_) => {
                let region = self.try_map_region(dyn_.region())?;
                let trait_ = self.try_map_trait(dyn_.trait_())?;
                let bindings: Vec<_> = dyn_
                    .bindings()
                    .map(|(key, value)| Ok((key.clone(), self.try_map_type(value)?)))
                    .collect::<Result<_, Self::Error>>()?;
                DynType::new(trait_, bindings).with_region(region).into()
            }
            Type::AssociatedType(projection) => self.try_map_projection(projection)?.into(),
        })
    }
}

/// Replaces generic parameters by what a [`ParamMapping`] says they stand for.
struct Substitute<'a>(&'a ParamMapping);

impl TypeMap for Substitute<'_> {
    fn map_type(&mut self, type_: &Type) -> Type {
        if let Some(mapped) = self.0.types().get(type_) {
            return mapped.clone();
        }
        self.map_parts(type_)
    }

    fn map_const(&mut self, value: &ConstParameterValue) -> ConstParameterValue {
        value.substitute_params(self.0)
    }

    fn map_region(&mut self, region: &Region) -> Region {
        self.0.substitute_region(region)
    }
}

/// `type_` with the generic parameters in it replaced according to `mapping`.
///
/// Unlike [`Type::substitute_params`], this looks nothing up: an associated type stays the
/// projection it is, with the parameters inside it replaced, however much is known about
/// its self type afterwards. Working out what it stands for is left to
/// [normalization](super::InferTable::normalize), which can wait for inference variables
/// to be resolved first.
pub fn substitute(mapping: &ParamMapping, type_: &Type) -> Type {
    Substitute(mapping).map_type(type_)
}

/// [`substitute`] for a trait with its generic arguments.
pub fn substitute_trait(mapping: &ParamMapping, trait_: &TraitInstance) -> TraitInstance {
    Substitute(mapping).map_trait(trait_)
}

/// [`substitute`] for an associated type that has not been worked out.
pub fn substitute_projection(
    mapping: &ParamMapping,
    projection: &UnresolvedAssociatedType,
) -> UnresolvedAssociatedType {
    Substitute(mapping).map_projection(projection)
}
