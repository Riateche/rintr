use crate::{
    definitions::{ConstParameterValue, ParamMapping, ParameterValue, TraitInstance},
    type_::{
        ArrayType, DynType, EnumType, FnType, PointerType, RefType, Region, StructType, TupleType,
        Type, UnionType, UnresolvedAssociatedType,
    },
};

/// A rewrite of types that goes through a type part by part.
///
/// An implementation says what becomes of a type in [`Self::map_type`], and calls
/// [`Self::map_parts`] from there for a type it has nothing to say about itself, which
/// sends each part of that type through `map_type` in turn.
pub trait TypeMap {
    fn map_type(&mut self, type_: &Type) -> Type;

    fn map_const(&mut self, value: &ConstParameterValue) -> ConstParameterValue {
        value.clone()
    }

    /// What becomes of the region of a reference, or of a lifetime argument of a struct,
    /// enum or union.
    fn map_region(&mut self, region: &Region) -> Region {
        region.clone()
    }

    fn map_regions(&mut self, regions: &[Region]) -> Vec<Region> {
        regions
            .iter()
            .map(|region| self.map_region(region))
            .collect()
    }

    fn map_value(&mut self, value: &ParameterValue) -> ParameterValue {
        match value {
            ParameterValue::Type(type_) => ParameterValue::Type(self.map_type(type_)),
            ParameterValue::Const(value) => ParameterValue::Const(self.map_const(value)),
        }
    }

    fn map_values(&mut self, values: &[ParameterValue]) -> Vec<ParameterValue> {
        values.iter().map(|value| self.map_value(value)).collect()
    }

    fn map_types(&mut self, types: &[Type]) -> Vec<Type> {
        types.iter().map(|type_| self.map_type(type_)).collect()
    }

    fn map_trait(&mut self, trait_: &TraitInstance) -> TraitInstance {
        TraitInstance::new(trait_.trait_().clone(), self.map_values(trait_.params()))
    }

    fn map_projection(
        &mut self,
        projection: &UnresolvedAssociatedType,
    ) -> UnresolvedAssociatedType {
        UnresolvedAssociatedType::new(
            self.map_type(projection.self_type()),
            self.map_trait(projection.trait_()),
            projection.ident().clone(),
        )
    }

    /// `type_` rebuilt from its parts, each of them mapped. A type without parts is
    /// returned as it is.
    fn map_parts(&mut self, type_: &Type) -> Type {
        match type_ {
            Type::Numeric(_)
            | Type::Str
            | Type::Never
            | Type::Parameter(_)
            | Type::Infer
            | Type::Unknown(_)
            | Type::Closure(_) => type_.clone(),
            Type::Slice(slice) => Type::new_slice(self.map_type(slice.item())),
            Type::Array(array) => {
                ArrayType::new(self.map_type(array.item()), self.map_const(array.length())).into()
            }
            Type::Tuple(tuple) => TupleType::new(self.map_types(tuple.fields())).into(),
            Type::Enum(enum_) => {
                let regions = self.map_regions(enum_.regions());
                EnumType::new(
                    enum_.enum_scope_path().clone(),
                    self.map_values(enum_.params()),
                )
                .with_regions(regions)
                .into()
            }
            Type::Struct(struct_) => {
                let regions = self.map_regions(struct_.regions());
                StructType::new(
                    struct_.struct_scope_path().clone(),
                    self.map_values(struct_.params()),
                )
                .with_regions(regions)
                .into()
            }
            Type::Union(union_) => {
                let regions = self.map_regions(union_.regions());
                UnionType::new(
                    union_.union_scope_path().clone(),
                    self.map_values(union_.params()),
                )
                .with_regions(regions)
                .into()
            }
            Type::Fn(fn_) => FnType::new(
                self.map_types(fn_.arguments()),
                self.map_type(fn_.return_type()),
            )
            .with_unsafe(fn_.is_unsafe())
            .into(),
            Type::Ref(ref_) => {
                // Before the target: regions are met in the order they are written.
                let region = self.map_region(ref_.region());
                RefType::new(self.map_type(ref_.target()), ref_.is_mutable())
                    .with_region(region)
                    .into()
            }
            Type::Pointer(pointer) => {
                PointerType::new(self.map_type(pointer.target()), pointer.is_mutable()).into()
            }
            Type::Dyn(dyn_) => {
                let trait_ = self.map_trait(dyn_.trait_());
                let bindings: Vec<_> = dyn_
                    .bindings()
                    .map(|(key, value)| (key.clone(), self.map_type(value)))
                    .collect();
                DynType::new(trait_, bindings).into()
            }
            Type::AssociatedType(projection) => self.map_projection(projection).into(),
        }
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
