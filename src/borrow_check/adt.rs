//! Structs, enums and unions as the checker sees them: how many lifetimes a type takes, what
//! its fields are declared as, and which way its lifetimes vary.
//!
//! A closure is a struct of its captures here, and has no lifetimes written anywhere. Every
//! lifetime in the types of its captures counts as a lifetime parameter of it, in the order
//! they come.

use {
    crate::{
        Error, ErrorLevel, Result, ScopePath,
        borrow_check::{
            lenient,
            regions::{Instantiate, RegionVids, Variance, as_vid, regions_in},
        },
        definitions::{FieldsDefinitionKind, Knowns, Outlives, Parameter, ParameterValue},
        infer::TryTypeMap,
        packages::Definitions,
        type_::{ClosureType, LifetimeParameter, Region, RegionVid, Type, TypeParameter},
    },
    std::{
        cell::RefCell,
        collections::{HashMap, HashSet},
        rc::Rc,
    },
};

/// What is written where a struct, enum or union is declared, or what a closure captures.
enum Declaration {
    Adt {
        lifetimes: Vec<LifetimeParameter>,
        parameters: Vec<Parameter>,
        /// The declared types of the fields of each variant.
        variants: Vec<Vec<Type>>,
    },
    Closure {
        parameters: Vec<Parameter>,
        /// The types of the captures, whose lifetimes have no names.
        captures: Vec<Type>,
    },
}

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

pub fn adt_parts(type_: &Type) -> Option<(&ScopePath, &[ParameterValue], &[Region])> {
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
    pub fn map_parts(
        &self,
        map: &mut impl TryTypeMap<Error = Error>,
        type_: &Type,
    ) -> Result<Type> {
        let mapped = map.try_map_parts(type_)?;
        let Some(count) = self.region_count(type_)? else {
            return Ok(mapped);
        };
        let mut regions = adt_regions(&mapped).unwrap_or_default().to_vec();
        regions.truncate(count);
        while regions.len() < count {
            regions.push(map.try_map_region(&Region::Erased)?);
        }
        Ok(with_adt_regions(mapped, regions))
    }

    /// How many lifetime parameters the declaration of `type_` has. `None` if it is not a
    /// struct, enum or union.
    fn region_count(&self, type_: &Type) -> Result<Option<usize>> {
        let Some((path, _, _)) = adt_parts(type_) else {
            return Ok(None);
        };
        let shape = self.shape(type_, path)?;
        Ok(Some(shape.map_or(0, |shape| shape.lifetimes.len())))
    }

    /// The declaration of `type_`, which is at `path`. `None` if it cannot be read, which
    /// is left out.
    fn shape(&self, type_: &Type, path: &ScopePath) -> Result<Option<Rc<Shape>>> {
        let known = self.shapes.borrow().get(path).cloned();
        let shape = match known {
            Some(shape) => shape,
            None => {
                let shape = self.calculate_shape(type_)?.map(Rc::new);
                self.shapes.borrow_mut().insert(path.clone(), shape.clone());
                shape
            }
        };
        if shape.is_none() {
            lenient(format_args!("`{type_}`, whose declaration cannot be read"))?;
        }
        Ok(shape)
    }

    fn calculate_shape(&self, type_: &Type) -> Result<Option<Shape>> {
        let Some(declaration) = self.declaration(type_) else {
            return Ok(None);
        };
        let (lifetimes, parameters, variants) = match declaration {
            Declaration::Adt {
                lifetimes,
                parameters,
                variants,
            } => (
                lifetimes.into_iter().map(Region::Param).collect(),
                parameters,
                variants,
            ),
            // Nothing names the lifetimes of the captures, so they are named here.
            Declaration::Closure {
                parameters,
                captures,
            } => {
                let mut number = Number {
                    adts: self,
                    count: 0,
                };
                let captures = captures
                    .iter()
                    .map(|capture| number.try_map_type(capture))
                    .collect::<Result<Vec<Type>>>()?;
                let lifetimes = (0..number.count).map(Region::Anon).collect();
                (lifetimes, parameters, vec![captures])
            }
        };
        Ok(Some(Shape {
            lifetimes,
            parameters,
            variants,
        }))
    }

    /// What the declaration of `type_` says, as it is written. `None` if `type_` is not a
    /// struct, enum or union, or its declaration cannot be read.
    fn declaration(&self, type_: &Type) -> Option<Declaration> {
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
                    return Some(Declaration::Closure {
                        parameters: definition.params().params().to_vec(),
                        captures: fields(definition.fields()),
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
        Some(Declaration::Adt {
            lifetimes,
            parameters,
            variants,
        })
    }

    /// The types of all the fields of a value of type `type_`, in every variant it has.
    /// `None` if one of them cannot be said, as [`Self::field_type`] has it.
    pub fn field_types(
        &self,
        vids: &RegionVids,
        static_region: RegionVid,
        type_: &Type,
    ) -> Result<Option<Vec<Type>>> {
        let Some((path, _, _)) = adt_parts(type_) else {
            lenient(format_args!("the fields of `{type_}`"))?;
            return Ok(None);
        };
        let Some(shape) = self.shape(type_, path)? else {
            return Ok(None);
        };
        let mut fields = Vec::new();
        for (variant, declared) in shape.variants.iter().enumerate() {
            for index in 0..declared.len() {
                match self.field_type(vids, static_region, type_, variant, index)? {
                    Some(field) => fields.push(field),
                    None => return Ok(None),
                }
            }
        }
        Ok(Some(fields))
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
    ) -> Result<Option<Type>> {
        let Some((path, values, regions)) = adt_parts(type_) else {
            lenient(format_args!("a field of `{type_}`"))?;
            return Ok(None);
        };
        let Some(shape) = self.shape(type_, path)? else {
            return Ok(None);
        };
        let declared = shape
            .variants
            .get(variant)
            .and_then(|fields| fields.get(index));
        let Some(declared) = declared else {
            lenient(format_args!("a field of `{type_}` that it does not have"))?;
            return Ok(None);
        };

        let (mut named, arguments) = instantiation(&shape, values, regions, static_region);
        let field = Instantiate {
            vids,
            adts: self,
            named: &mut named,
            arguments: &arguments,
        }
        .try_map_type(declared)?;
        let is_worked_out = !field
            .all_inner_types()
            .any(|inner| matches!(inner, Type::AssociatedType(_)));
        if !is_worked_out {
            lenient(format_args!(
                "a field of `{type_}` whose type has an associated type in it"
            ))?;
            return Ok(None);
        }
        Ok(Some(field))
    }

    /// What `type_` being a type at all says about its regions, as `(longer, shorter)`
    /// pairs: what a reference points at outlives the reference, and a struct, enum or
    /// union brings the bounds it is declared with and those of its fields.
    ///
    /// The body of a function takes these as given for the types of its signature.
    pub fn implied_outlives(
        &self,
        vids: &RegionVids,
        static_region: RegionVid,
        knowns: &Knowns,
        type_: &Type,
        out: &mut Vec<(RegionVid, RegionVid)>,
    ) -> Result<()> {
        self.add_implied_outlives(vids, static_region, knowns, type_, &mut Vec::new(), out)
    }

    fn add_implied_outlives(
        &self,
        vids: &RegionVids,
        static_region: RegionVid,
        knowns: &Knowns,
        type_: &Type,
        in_progress: &mut Vec<ScopePath>,
        out: &mut Vec<(RegionVid, RegionVid)>,
    ) -> Result<()> {
        for inner in type_.all_inner_types() {
            match inner {
                Type::Ref(reference) => {
                    if let Some(shorter) = as_vid(reference.region()) {
                        let longer = regions_in(reference.target());
                        out.extend(longer.into_iter().map(|longer| (longer, shorter)));
                    }
                }
                Type::Struct(_) | Type::Enum(_) | Type::Union(_) => {
                    let Some((path, values, regions)) = adt_parts(inner) else {
                        continue;
                    };
                    // A type that borrows nothing has nothing to say. One that is a part
                    // of itself has said it already.
                    if regions_in(inner).is_empty() || in_progress.contains(path) {
                        continue;
                    }
                    let Some(shape) = self.shape(inner, path)? else {
                        continue;
                    };
                    let (mut named, arguments) =
                        instantiation(&shape, values, regions, static_region);
                    let level = ErrorLevel::Detailed;
                    for outlives in self.definitions.scope_outlives(path, knowns, level)? {
                        match outlives {
                            Outlives::Region(longer, shorter) => {
                                if let (Some(longer), Some(shorter)) =
                                    (named.get(&longer), named.get(&shorter))
                                {
                                    out.push((*longer, *shorter));
                                }
                            }
                            Outlives::Type(bounded, shorter) => {
                                let Some(shorter) = named.get(&shorter).copied() else {
                                    continue;
                                };
                                let bounded = Instantiate {
                                    vids,
                                    adts: self,
                                    named: &mut named,
                                    arguments: &arguments,
                                }
                                .try_map_type(&bounded)?;
                                let longer = regions_in(&bounded);
                                out.extend(longer.into_iter().map(|longer| (longer, shorter)));
                            }
                        }
                    }
                    let Some(fields) = self.field_types(vids, static_region, inner)? else {
                        continue;
                    };
                    in_progress.push(path.clone());
                    for field in &fields {
                        self.add_implied_outlives(
                            vids,
                            static_region,
                            knowns,
                            field,
                            in_progress,
                            out,
                        )?;
                    }
                    in_progress.pop();
                }
                _ => {}
            }
        }
        Ok(())
    }

    /// Which way each lifetime of `type_` varies. `None` for one that no field uses.
    ///
    /// A type parameter is taken as covariant wherever it is used, and a type that is part
    /// of its own declaration as not using its lifetimes there. Both ask for less than the
    /// exact answer would.
    pub fn variances(&self, type_: &Type) -> Result<Rc<Vec<Option<Variance>>>> {
        let Some((path, _, _)) = adt_parts(type_) else {
            return Ok(Rc::default());
        };
        if let Some(variances) = self.variances.borrow().get(path) {
            return Ok(variances.clone());
        }
        let Some(shape) = self.shape(type_, path)? else {
            return Ok(Rc::default());
        };
        let mut variances = vec![None; shape.lifetimes.len()];
        if !self.in_progress.borrow_mut().insert(path.clone()) {
            if !variances.is_empty() {
                lenient(format_args!(
                    "the lifetimes of `{type_}`, which is a part of its own declaration"
                ))?;
            }
            return Ok(Rc::new(variances));
        }
        let fields = shape.variants.iter().flatten().try_for_each(|field| {
            self.field_variances(field, Variance::Covariant, &shape.lifetimes, &mut variances)
        });
        self.in_progress.borrow_mut().remove(path);
        fields?;
        let variances = Rc::new(variances);
        self.variances
            .borrow_mut()
            .insert(path.clone(), variances.clone());
        Ok(variances)
    }

    /// Note in `out` how the lifetimes `names` are used in `type_`, which is itself used
    /// with `variance`.
    fn field_variances(
        &self,
        type_: &Type,
        variance: Variance,
        names: &[Region],
        out: &mut [Option<Variance>],
    ) -> Result<()> {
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
                self.field_variances(reference.target(), target, names, out)?;
            }
            Type::Pointer(pointer) => {
                let target = if pointer.is_mutable() {
                    Variance::Invariant
                } else {
                    variance
                };
                self.field_variances(pointer.target(), target, names, out)?;
            }
            Type::Tuple(tuple) => {
                for field in tuple.fields() {
                    self.field_variances(field, variance, names, out)?;
                }
            }
            Type::Array(array) => self.field_variances(array.item(), variance, names, out)?,
            Type::Slice(slice) => self.field_variances(slice.item(), variance, names, out)?,
            Type::Fn(fn_) => {
                for argument in fn_.arguments() {
                    self.field_variances(argument, variance.flipped(), names, out)?;
                }
                self.field_variances(fn_.return_type(), variance, names, out)?;
            }
            Type::Dyn(dyn_) => {
                let values = dyn_.trait_().params().iter();
                let types = values.filter_map(|value| match value {
                    ParameterValue::Type(type_) => Some(type_),
                    ParameterValue::Const(_) => None,
                });
                for part in types.chain(dyn_.binding_values()) {
                    self.field_variances(part, Variance::Invariant, names, out)?;
                }
            }
            Type::Struct(_) | Type::Enum(_) | Type::Union(_) => {
                let Some((_, values, regions)) = adt_parts(type_) else {
                    return Ok(());
                };
                let inner = self.variances(type_)?;
                for (region, inner) in regions.iter().zip(inner.iter()) {
                    if let Some(inner) = inner {
                        note(region, variance.then(*inner));
                    }
                }
                for value in values {
                    if let ParameterValue::Type(value) = value {
                        self.field_variances(value, variance, names, out)?;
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
        Ok(())
    }
}

/// What the lifetimes and the type parameters of a declaration stand for in a type made
/// from it, which has the lifetime arguments `regions` and the other arguments `values`.
fn instantiation(
    shape: &Shape,
    values: &[ParameterValue],
    regions: &[Region],
    static_region: RegionVid,
) -> (HashMap<Region, RegionVid>, HashMap<TypeParameter, Type>) {
    let mut named = HashMap::from([(Region::Static, static_region)]);
    for (name, region) in shape.lifetimes.iter().zip(regions) {
        if let Some(vid) = as_vid(region) {
            named.insert(name.clone(), vid);
        }
    }
    let mut arguments = HashMap::new();
    for (parameter, value) in shape.parameters.iter().zip(values) {
        if let (Parameter::Type(parameter), ParameterValue::Type(value)) = (parameter, value) {
            arguments.insert(parameter.clone(), value.clone());
        }
    }
    (named, arguments)
}

/// Gives every lifetime of a type a name of its own, counting from zero.
struct Number<'a, 'b> {
    adts: &'a Adts<'b>,
    count: u32,
}

impl TryTypeMap for Number<'_, '_> {
    type Error = Error;

    fn try_map_type(&mut self, type_: &Type) -> Result<Type> {
        let adts = self.adts;
        adts.map_parts(self, type_)
    }

    fn try_map_region(&mut self, _region: &Region) -> Result<Region> {
        let region = Region::Anon(self.count);
        self.count += 1;
        Ok(region)
    }
}
