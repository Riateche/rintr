//! Structs, enums and unions as the checker sees them: how many lifetimes a type takes, what
//! its fields are declared as, and which way its lifetimes vary.
//!
//! A closure is a struct of its captures here, and has no lifetimes written anywhere. Every
//! lifetime in the types of its captures counts as a lifetime parameter of it, in the order
//! they come.

use {
    crate::{
        ErrorLevel, ScopePath,
        borrow_check::regions::{Instantiate, RegionVids, Variance, as_vid},
        definitions::{FieldsDefinitionKind, Parameter, ParameterValue},
        infer::TypeMap,
        packages::Definitions,
        type_::{ClosureType, Region, RegionVid, Type, TypeParameter},
    },
    std::{
        cell::RefCell,
        collections::{HashMap, HashSet},
        rc::Rc,
    },
};

/// The declaration of a struct, enum or union, with nothing put in for its parameters.
struct Shape {
    /// What each lifetime parameter is called in `variants`.
    lifetimes: Vec<Region>,
    /// The generic parameters, in the order a type gives values for them.
    parameters: Vec<Parameter>,
    /// The declared types of the fields of each variant. A struct or a union is one variant.
    variants: Vec<Vec<Type>>,
}

pub struct Adts<'a> {
    definitions: Definitions<'a>,
    shapes: RefCell<HashMap<ScopePath, Option<Rc<Shape>>>>,
    variances: RefCell<HashMap<ScopePath, Rc<Vec<Option<Variance>>>>>,
    /// The types whose variances are being worked out.
    in_progress: RefCell<HashSet<ScopePath>>,
}

/// The lifetime arguments of a struct, enum or union type.
pub fn adt_regions(type_: &Type) -> Option<&[Region]> {
    match type_ {
        Type::Struct(struct_) => Some(struct_.regions()),
        Type::Enum(enum_) => Some(enum_.regions()),
        Type::Union(union_) => Some(union_.regions()),
        _ => None,
    }
}

fn adt_parts(type_: &Type) -> Option<(&ScopePath, &[ParameterValue], &[Region])> {
    match type_ {
        Type::Struct(struct_) => Some((
            struct_.struct_scope_path(),
            struct_.params(),
            struct_.regions(),
        )),
        Type::Enum(enum_) => Some((enum_.enum_scope_path(), enum_.params(), enum_.regions())),
        Type::Union(union_) => Some((union_.union_scope_path(), union_.params(), union_.regions())),
        _ => None,
    }
}

fn with_adt_regions(type_: Type, regions: Vec<Region>) -> Type {
    match type_ {
        Type::Struct(struct_) => struct_.with_regions(regions).into(),
        Type::Enum(enum_) => enum_.with_regions(regions).into(),
        Type::Union(union_) => union_.with_regions(regions).into(),
        other => other,
    }
}

impl<'a> Adts<'a> {
    pub fn new(definitions: Definitions<'a>) -> Self {
        Self {
            definitions,
            shapes: RefCell::default(),
            variances: RefCell::default(),
            in_progress: RefCell::default(),
        }
    }

    pub fn definitions(&self) -> Definitions<'a> {
        self.definitions
    }

    /// `type_` with each of its parts mapped. If it is a struct, enum or union, it comes
    /// back with one lifetime argument for each lifetime parameter of its declaration,
    /// whatever it had: a type that type inference made up has none.
    pub fn map_parts(&self, map: &mut impl TypeMap, type_: &Type) -> Type {
        let mapped = map.map_parts(type_);
        let Some(count) = self.region_count(type_) else {
            return mapped;
        };
        let mut regions = adt_regions(&mapped).unwrap_or_default().to_vec();
        regions.truncate(count);
        while regions.len() < count {
            regions.push(map.map_region(&Region::Erased));
        }
        with_adt_regions(mapped, regions)
    }

    /// How many lifetime parameters the declaration of `type_` has. `None` if it is not a
    /// struct, enum or union.
    fn region_count(&self, type_: &Type) -> Option<usize> {
        let (path, _, _) = adt_parts(type_)?;
        Some(
            self.shape(type_, path)
                .map_or(0, |shape| shape.lifetimes.len()),
        )
    }

    fn shape(&self, type_: &Type, path: &ScopePath) -> Option<Rc<Shape>> {
        if let Some(shape) = self.shapes.borrow().get(path) {
            return shape.clone();
        }
        let shape = self.calculate_shape(type_).map(Rc::new);
        self.shapes.borrow_mut().insert(path.clone(), shape.clone());
        shape
    }

    fn calculate_shape(&self, type_: &Type) -> Option<Shape> {
        let level = ErrorLevel::Minimal;
        let fields = |fields: &FieldsDefinitionKind| -> Vec<Type> {
            fields.fields().map(|field| field.type_().clone()).collect()
        };
        let (lifetimes, parameters, variants) = match type_ {
            Type::Struct(struct_) => {
                if struct_.is_closure() {
                    let path = struct_.struct_scope_path();
                    let definition = {
                        let caches = self.definitions.package_caches(path.package_id()).ok()?;
                        let closures = caches.resolved_closures.lock();
                        closures
                            .get(&ClosureType::new(path.clone()))?
                            .struct_definition
                            .clone()
                    };
                    // Nothing names the lifetimes of the captures, so they are named here.
                    let mut number = Number {
                        adts: self,
                        count: 0,
                    };
                    let captures: Vec<Type> = fields(definition.fields())
                        .iter()
                        .map(|capture| number.map_type(capture))
                        .collect();
                    return Some(Shape {
                        lifetimes: (0..number.count).map(Region::Anon).collect(),
                        parameters: definition.params().params().to_vec(),
                        variants: vec![captures],
                    });
                } else {
                    let path = struct_.struct_scope_path();
                    let item = self.definitions.item_graph.struct_item(path).ok()?;
                    let definition = item.definition(self.definitions, level).ok()?;
                    let parameters = definition.params().params().to_vec();
                    let variants = vec![fields(definition.fields())];
                    (item.lifetime_params().to_vec(), parameters, variants)
                }
            }
            Type::Enum(enum_) => {
                let path = enum_.enum_scope_path();
                let item = self.definitions.item_graph.enum_item(path).ok()?;
                let definition = item.definition(self.definitions, level).ok()?;
                let mut variants = definition.variants();
                variants.sort_by_key(|variant| variant.index());
                let variants = variants
                    .iter()
                    .map(|variant| fields(variant.fields()))
                    .collect();
                let parameters = definition.params().params().to_vec();
                (item.lifetime_params().to_vec(), parameters, variants)
            }
            Type::Union(union_) => {
                let path = union_.union_scope_path();
                let item = self.definitions.item_graph.union_item(path).ok()?;
                let definition = item.definition(self.definitions, level).ok()?;
                let parameters = definition.params().params().to_vec();
                let variants = vec![fields(definition.fields())];
                (item.lifetime_params().to_vec(), parameters, variants)
            }
            _ => return None,
        };
        Some(Shape {
            lifetimes: lifetimes.into_iter().map(Region::Param).collect(),
            parameters,
            variants,
        })
    }

    /// The type of a field of a value of type `type_`, which is a struct, enum or union as
    /// the checker has it: with a region variable for each of its lifetimes. `variant` is
    /// zero for a struct or a union.
    ///
    /// This is the type the field is declared with, speaking of the lifetimes and the type
    /// arguments of `type_`. `None` if that cannot be said without working out an
    /// associated type.
    pub fn field_type(
        &self,
        vids: &RegionVids,
        static_region: RegionVid,
        type_: &Type,
        variant: usize,
        index: usize,
    ) -> Option<Type> {
        let (path, values, regions) = adt_parts(type_)?;
        let shape = self.shape(type_, path)?;
        let declared = shape.variants.get(variant)?.get(index)?;

        let mut named = HashMap::from([(Region::Static, static_region)]);
        for (name, region) in shape.lifetimes.iter().zip(regions) {
            if let Some(vid) = as_vid(region) {
                named.insert(name.clone(), vid);
            }
        }
        let mut arguments = HashMap::<TypeParameter, Type>::new();
        for (parameter, value) in shape.parameters.iter().zip(values) {
            if let (Parameter::Type(parameter), ParameterValue::Type(value)) = (parameter, value) {
                arguments.insert(parameter.clone(), value.clone());
            }
        }
        let field = Instantiate {
            vids,
            adts: self,
            named: &mut named,
            arguments: &arguments,
        }
        .map_type(declared);
        let is_worked_out = !field
            .all_inner_types()
            .any(|inner| matches!(inner, Type::AssociatedType(_)));
        is_worked_out.then_some(field)
    }

    /// Which way each lifetime of `type_` varies. `None` for one that no field uses.
    ///
    /// A type parameter is taken as covariant wherever it is used, and a type that is part
    /// of its own declaration as not using its lifetimes there. Both ask for less than the
    /// exact answer would.
    pub fn variances(&self, type_: &Type) -> Rc<Vec<Option<Variance>>> {
        let Some((path, _, _)) = adt_parts(type_) else {
            return Rc::default();
        };
        if let Some(variances) = self.variances.borrow().get(path) {
            return variances.clone();
        }
        let Some(shape) = self.shape(type_, path) else {
            return Rc::default();
        };
        let mut variances = vec![None; shape.lifetimes.len()];
        if !self.in_progress.borrow_mut().insert(path.clone()) {
            return Rc::new(variances);
        }
        for field in shape.variants.iter().flatten() {
            self.field_variances(field, Variance::Covariant, &shape.lifetimes, &mut variances);
        }
        self.in_progress.borrow_mut().remove(path);
        let variances = Rc::new(variances);
        self.variances
            .borrow_mut()
            .insert(path.clone(), variances.clone());
        variances
    }

    /// Note in `out` how the lifetimes `names` are used in `type_`, which is itself used
    /// with `variance`.
    fn field_variances(
        &self,
        type_: &Type,
        variance: Variance,
        names: &[Region],
        out: &mut [Option<Variance>],
    ) {
        let mut note = |region: &Region, variance: Variance| {
            if let Some(index) = names.iter().position(|name| name == region) {
                out[index] = Some(match out[index] {
                    None => variance,
                    Some(known) if known == variance => known,
                    Some(_) => Variance::Invariant,
                });
            }
        };
        match type_ {
            Type::Ref(reference) => {
                note(reference.region(), variance);
                let target = if reference.is_mutable() {
                    Variance::Invariant
                } else {
                    variance
                };
                self.field_variances(reference.target(), target, names, out);
            }
            Type::Pointer(pointer) => {
                let target = if pointer.is_mutable() {
                    Variance::Invariant
                } else {
                    variance
                };
                self.field_variances(pointer.target(), target, names, out);
            }
            Type::Tuple(tuple) => {
                for field in tuple.fields() {
                    self.field_variances(field, variance, names, out);
                }
            }
            Type::Array(array) => self.field_variances(array.item(), variance, names, out),
            Type::Slice(slice) => self.field_variances(slice.item(), variance, names, out),
            Type::Fn(fn_) => {
                for argument in fn_.arguments() {
                    self.field_variances(argument, variance.flipped(), names, out);
                }
                self.field_variances(fn_.return_type(), variance, names, out);
            }
            Type::Dyn(dyn_) => {
                let values = dyn_.trait_().params().iter();
                let types = values.filter_map(|value| match value {
                    ParameterValue::Type(type_) => Some(type_),
                    ParameterValue::Const(_) => None,
                });
                for part in types.chain(dyn_.binding_values()) {
                    self.field_variances(part, Variance::Invariant, names, out);
                }
            }
            Type::Struct(_) | Type::Enum(_) | Type::Union(_) => {
                let Some((_, values, regions)) = adt_parts(type_) else {
                    return;
                };
                let inner = self.variances(type_);
                for (region, inner) in regions.iter().zip(inner.iter()) {
                    if let Some(inner) = inner {
                        note(region, variance.then(*inner));
                    }
                }
                for value in values {
                    if let ParameterValue::Type(value) = value {
                        self.field_variances(value, variance, names, out);
                    }
                }
            }
            Type::Numeric(_)
            | Type::Str
            | Type::Never
            | Type::Parameter(_)
            | Type::Infer
            | Type::Unknown(_)
            | Type::Closure(_)
            | Type::AssociatedType(_) => {}
        }
    }
}

/// Gives every lifetime of a type a name of its own, counting from zero.
struct Number<'a, 'b> {
    adts: &'a Adts<'b>,
    count: u32,
}

impl TypeMap for Number<'_, '_> {
    fn map_type(&mut self, type_: &Type) -> Type {
        let adts = self.adts;
        adts.map_parts(self, type_)
    }

    fn map_region(&mut self, _region: &Region) -> Region {
        let region = Region::Anon(self.count);
        self.count += 1;
        region
    }
}
