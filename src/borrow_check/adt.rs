//! Structs, enums and unions as the checker sees them: how many lifetimes a type takes, what
//! its fields are declared as, and which way its lifetimes vary.
//!
//! A closure is a struct of its captures here, and has no lifetimes written anywhere. Every
//! lifetime in the types of its captures counts as a lifetime parameter of it, in the order
//! they come, and after them every lifetime in the type it returns: `F::Output` is a type
//! that is read off `F`, so what a closure returns has to be in its type.
//!
//! Which way a type varies in a lifetime or in a type parameter follows from how its fields
//! use them, and a field can be of a type that is declared in terms of the first one. So the
//! variances of all the types that are reached from one are worked out together: each
//! starts as not used at all, and the fields are gone through again and again, until that
//! brings nothing new.

use {
    crate::{
        Error, ErrorLevel, Result, ScopePath, bail,
        borrow_check::{
            places::PlaceTypes,
            regions::{Instantiate, RegionVids, Variance, as_vid, regions_in},
            unsupported,
        },
        definitions::{Bound, FieldsDefinitionKind, Parameter, ParameterValue, Requirement},
        infer::TryTypeMap,
        packages::Definitions,
        type_::{ClosureType, Region, RegionVid, Type, TypeParameter},
        type_check::ResolvedClosure,
        well_known::WELL_KNOWN,
    },
    indexmap::IndexMap,
    std::{cell::RefCell, collections::HashMap, rc::Rc},
};

/// What is written where a struct, enum or union is declared, or what a closure captures.
enum Declaration {
    Adt {
        parameters: Vec<Parameter>,
        /// The declared types of the fields of each variant.
        variants: Vec<Vec<Type>>,
    },
    Closure {
        parameters: Vec<Parameter>,
        /// The types of the captures, whose lifetimes have no names.
        captures: Vec<Type>,
        /// What a call of the closure returns.
        returned: Type,
    },
}

/// The declaration of a struct, enum or union, with nothing put in for its parameters.
struct Shape {
    /// The generic parameters, in the order a type gives values for them. A lifetime
    /// parameter is called [`Region::Param`] in `variants`.
    parameters: Vec<Parameter>,
    /// What the lifetime of each capture is called in `variants`, if this is a closure:
    /// the type of a closure has no parameters for those.
    captures: Vec<Region>,
    /// The declared types of the fields of each variant. A struct or a union is one variant.
    variants: Vec<Vec<Type>>,
    /// What a call returns, if this is a closure.
    returned: Option<Type>,
}

/// Which way a struct, enum or union varies in each of its generic parameters, lifetimes
/// among them, in the order a type gives values for them. And which way a closure varies
/// in the lifetime of each of its captures.
///
/// One that no field uses is invariant, which asks for the most. The compiler does not
/// let a type be declared with one of those anyway.
#[derive(Debug, Default)]
pub struct Variances {
    pub parameters: Vec<Variance>,
    pub captures: Vec<Variance>,
}

/// [`Variances`] while they are being worked out. `None` is not used so far.
#[derive(Debug, Clone, PartialEq)]
struct Estimate {
    parameters: Vec<Option<Variance>>,
    captures: Vec<Option<Variance>>,
}

impl Estimate {
    fn unused(shape: &Shape) -> Self {
        Self {
            parameters: vec![None; shape.parameters.len()],
            captures: vec![None; shape.captures.len()],
        }
    }
}

impl From<&Variances> for Estimate {
    fn from(variances: &Variances) -> Self {
        Self {
            parameters: variances.parameters.iter().copied().map(Some).collect(),
            captures: variances.captures.iter().copied().map(Some).collect(),
        }
    }
}

/// The types whose variances are being worked out together, with what is known so far.
type Estimates = IndexMap<ScopePath, (Rc<Shape>, Estimate)>;

fn join(known: &mut Option<Variance>, variance: Variance) {
    *known = Some(match *known {
        None => variance,
        Some(known) => {
            if known == variance {
                known
            } else {
                Variance::Invariant
            }
        }
    });
}

pub struct Adts<'a> {
    definitions: Definitions<'a>,
    shapes: RefCell<HashMap<ScopePath, Rc<Shape>>>,
    variances: RefCell<HashMap<ScopePath, Rc<Variances>>>,
}

/// The regions a struct, enum or union type has itself: the lifetimes of the captures of a
/// closure, and then its lifetime arguments. None for any other type.
pub fn adt_regions(type_: &Type) -> impl Iterator<Item = &Region> {
    let (values, captures): (&[ParameterValue], &[Region]) = match adt_parts(type_) {
        Some((_, values, captures)) => (values, captures),
        None => (&[], &[]),
    };
    let arguments = values.iter().filter_map(ParameterValue::as_region);
    captures.iter().chain(arguments)
}

/// Where a struct, enum or union type is declared, its generic arguments, and the
/// lifetimes of its captures if it is a closure.
pub fn adt_parts(type_: &Type) -> Option<(&ScopePath, &[ParameterValue], &[Region])> {
    match type_ {
        Type::Struct(struct_) => Some((
            struct_.struct_scope_path(),
            struct_.params(),
            struct_.capture_regions(),
        )),
        Type::Enum(enum_) => Some((enum_.enum_scope_path(), enum_.params(), &[])),
        Type::Union(union_) => Some((union_.union_scope_path(), union_.params(), &[])),
        _ => None,
    }
}

impl<'a> Adts<'a> {
    pub fn new(definitions: Definitions<'a>) -> Self {
        Self {
            definitions,
            shapes: RefCell::default(),
            variances: RefCell::default(),
        }
    }

    pub fn definitions(&self) -> Definitions<'a> {
        self.definitions
    }

    /// `type_` with each of its parts mapped. If it is a closure, it comes back with a
    /// region for the lifetime of each of its captures, whatever it had: only the checker
    /// gives a closure type those.
    pub fn map_parts(
        &self,
        map: &mut impl TryTypeMap<Error = Error>,
        type_: &Type,
    ) -> Result<Type> {
        let mapped = map.try_map_parts(type_)?;
        let Type::Struct(struct_) = mapped else {
            return Ok(mapped);
        };
        if !struct_.is_closure() {
            return Ok(struct_.into());
        }
        let count = self
            .shape(type_, struct_.struct_scope_path())?
            .captures
            .len();
        let mut regions = struct_.capture_regions().to_vec();
        regions.truncate(count);
        while regions.len() < count {
            regions.push(map.try_map_region(&Region::Erased)?);
        }
        Ok(struct_.with_capture_regions(regions).into())
    }

    /// The declaration of `type_`, a struct, enum or union that is declared at `path`.
    fn shape(&self, type_: &Type, path: &ScopePath) -> Result<Rc<Shape>> {
        if let Some(shape) = self.shapes.borrow().get(path) {
            return Ok(shape.clone());
        }
        let shape = Rc::new(self.calculate_shape(type_)?);
        self.shapes.borrow_mut().insert(path.clone(), shape.clone());
        Ok(shape)
    }

    fn calculate_shape(&self, type_: &Type) -> Result<Shape> {
        let (captures, parameters, variants, returned) = match self.declaration(type_)? {
            Declaration::Adt {
                parameters,
                variants,
            } => (Vec::new(), parameters, variants, None),
            // Nothing names the lifetimes of the captures, so they are named here.
            Declaration::Closure {
                parameters,
                captures,
                returned,
            } => {
                let mut number = Number {
                    adts: self,
                    count: 0,
                };
                let captures = captures
                    .iter()
                    .map(|capture| number.try_map_type(capture))
                    .collect::<Result<Vec<Type>>>()?;
                let returned = number.try_map_type(&returned)?;
                let names = (0..number.count).map(Region::Anon).collect();
                (names, parameters, vec![captures], Some(returned))
            }
        };
        Ok(Shape {
            captures,
            parameters,
            variants,
            returned,
        })
    }

    /// The closure whose type is declared at `path`.
    pub fn closure(&self, path: &ScopePath) -> Result<ResolvedClosure> {
        let caches = self.definitions.package_caches(path.package_id())?;
        let closures = caches.resolved_closures.lock();
        match closures.get(&ClosureType::new(path.clone())) {
            Some(closure) => Ok(closure.clone()),
            None => bail!(
                ErrorLevel::Detailed,
                "borrow check met the closure `{path}` before its body was checked"
            ),
        }
    }

    /// What a call of a closure of type `type_` returns, in the lifetimes of that type.
    /// `None` if `type_` is not a closure.
    pub fn closure_return(
        &self,
        vids: &RegionVids,
        static_region: RegionVid,
        type_: &Type,
    ) -> Result<Option<Type>> {
        let Some((path, values, regions)) = adt_parts(type_) else {
            return Ok(None);
        };
        let shape = self.shape(type_, path)?;
        let Some(returned) = &shape.returned else {
            return Ok(None);
        };
        let (mut named, arguments) = instantiation(&shape, values, regions, static_region);
        let returned =
            Instantiate::new(vids, self, &mut named, &arguments).try_map_type(returned)?;
        Ok(Some(returned))
    }

    /// What the declaration of `type_`, a struct, enum or union, says, as it is written.
    fn declaration(&self, type_: &Type) -> Result<Declaration> {
        let level = ErrorLevel::Detailed;
        let fields = |fields: &FieldsDefinitionKind| -> Vec<Type> {
            fields.fields().map(|field| field.type_().clone()).collect()
        };
        let (parameters, variants) = match type_ {
            Type::Struct(struct_) => {
                if struct_.is_closure() {
                    let path = struct_.struct_scope_path();
                    let closure = self.closure(path)?;
                    let definition = &closure.struct_definition;
                    return Ok(Declaration::Closure {
                        parameters: definition.params().params().to_vec(),
                        captures: fields(definition.fields()),
                        returned: closure.fn_once.fn_type().return_type().clone(),
                    });
                } else {
                    let path = struct_.struct_scope_path();
                    let item = self.definitions.item_graph.struct_item(path)?;
                    let definition = item.definition(self.definitions, level)?;
                    let parameters = definition.params().params().to_vec();
                    let variants = vec![fields(definition.fields())];
                    (parameters, variants)
                }
            }
            Type::Enum(enum_) => {
                let path = enum_.enum_scope_path();
                let item = self.definitions.item_graph.enum_item(path)?;
                let definition = item.definition(self.definitions, level)?;
                let mut variants = definition.variants();
                variants.sort_by_key(|variant| variant.index());
                let variants = variants
                    .iter()
                    .map(|variant| fields(variant.fields()))
                    .collect();
                let parameters = definition.params().params().to_vec();
                (parameters, variants)
            }
            Type::Union(union_) => {
                let path = union_.union_scope_path();
                let item = self.definitions.item_graph.union_item(path)?;
                let definition = item.definition(self.definitions, level)?;
                let parameters = definition.params().params().to_vec();
                let variants = vec![fields(definition.fields())];
                (parameters, variants)
            }
            _ => bail!(
                ErrorLevel::Detailed,
                "borrow check asked for the declaration of `{type_}`, which has none"
            ),
        };
        Ok(Declaration::Adt {
            parameters,
            variants,
        })
    }

    /// The type of a field of a value of type `type_`, which is a struct, enum or union as
    /// the checker has it: with a region variable for each of its lifetimes. `variant` is
    /// zero for a struct or a union.
    ///
    /// This is the type the field is declared with, speaking of the lifetimes and the type
    /// arguments of `type_`. An associated type in it is not worked out: see
    /// [`PlaceTypes::field`].
    pub fn field_type(
        &self,
        vids: &RegionVids,
        static_region: RegionVid,
        type_: &Type,
        variant: usize,
        index: usize,
    ) -> Result<Type> {
        let Some((path, values, regions)) = adt_parts(type_) else {
            bail!(unsupported(format_args!("a field of `{type_}`")));
        };
        let shape = self.shape(type_, path)?;
        let declared = shape
            .variants
            .get(variant)
            .and_then(|fields| fields.get(index));
        let Some(declared) = declared else {
            bail!(unsupported(format_args!(
                "a field of `{type_}` that it does not have"
            )));
        };

        let (mut named, arguments) = instantiation(&shape, values, regions, static_region);
        Instantiate::new(vids, self, &mut named, &arguments).try_map_type(declared)
    }

    /// Which way `type_`, a struct, enum or union, varies in its lifetimes and its generic
    /// parameters.
    pub fn variances(&self, type_: &Type) -> Result<Rc<Variances>> {
        let Some((path, _, _)) = adt_parts(type_) else {
            bail!(
                ErrorLevel::Detailed,
                "borrow check asked for the variances of `{type_}`, which has none"
            );
        };
        if let Some(variances) = self.variances.borrow().get(path) {
            return Ok(variances.clone());
        }
        let mut estimates = Estimates::new();
        let shape = self.shape(type_, path)?;
        let unused = Estimate::unused(&shape);
        estimates.insert(path.clone(), (shape, unused));
        loop {
            let mut is_changed = false;
            // Going through the fields of one type can add the types of those fields at
            // the end, which are then gone through in the same round.
            let mut index = 0;
            while let Some((path, (shape, known))) = estimates.get_index(index) {
                let (path, shape, known) = (path.clone(), shape.clone(), known.clone());
                let mut estimate = Estimate::unused(&shape);
                let fields = shape.variants.iter().flatten().chain(&shape.returned);
                for field in fields {
                    let variance = Variance::Covariant;
                    self.field_variances(field, variance, &shape, &mut estimate, &mut estimates)?;
                }
                // These two say what they are without a field that would: a marker stands
                // for a value of the type it names, and what is in a cell can be replaced
                // through a shared reference to it.
                if path == WELL_KNOWN.types.phantom_data {
                    estimate.parameters.fill(Some(Variance::Covariant));
                }
                if path == WELL_KNOWN.types.unsafe_cell {
                    estimate.parameters.fill(Some(Variance::Invariant));
                }
                if estimate != known {
                    is_changed = true;
                    estimates.insert(path, (shape, estimate));
                }
                index += 1;
            }
            if !is_changed {
                break;
            }
        }
        let mut variances = self.variances.borrow_mut();
        for (path, (_, estimate)) in estimates {
            let settle = |estimate: Vec<Option<Variance>>| {
                let settled = estimate.into_iter();
                settled
                    .map(|variance| variance.unwrap_or(Variance::Invariant))
                    .collect()
            };
            let settled = Variances {
                parameters: settle(estimate.parameters),
                captures: settle(estimate.captures),
            };
            variances.insert(path, Rc::new(settled));
        }
        match variances.get(path) {
            Some(variances) => Ok(variances.clone()),
            None => bail!(
                ErrorLevel::Detailed,
                "borrow check did not work out the variances of `{type_}`"
            ),
        }
    }

    /// What is known so far of the variances of `type_`, a struct, enum or union that is
    /// declared at `path`. A type that is met for the first time joins `estimates`.
    fn estimate(
        &self,
        type_: &Type,
        path: &ScopePath,
        estimates: &mut Estimates,
    ) -> Result<Estimate> {
        if let Some(variances) = self.variances.borrow().get(path) {
            return Ok(Estimate::from(&**variances));
        }
        if let Some((_, estimate)) = estimates.get(path) {
            return Ok(estimate.clone());
        }
        let shape = self.shape(type_, path)?;
        let unused = Estimate::unused(&shape);
        estimates.insert(path.clone(), (shape, unused.clone()));
        Ok(unused)
    }

    /// Note in `out` how the lifetimes and the parameters of the declaration `shape` are
    /// used in `type_`, the type of a field or a part of it, which is itself used with
    /// `variance`.
    fn field_variances(
        &self,
        type_: &Type,
        variance: Variance,
        shape: &Shape,
        out: &mut Estimate,
        estimates: &mut Estimates,
    ) -> Result<()> {
        fn note_region(shape: &Shape, out: &mut Estimate, region: &Region, variance: Variance) {
            if let Some(index) = shape.captures.iter().position(|name| name == region) {
                join(&mut out.captures[index], variance);
            }
            let Region::Param(region) = region else {
                return;
            };
            let index = shape
                .parameters
                .iter()
                .position(|declared| declared.as_lifetime() == Some(region));
            if let Some(index) = index {
                join(&mut out.parameters[index], variance);
            }
        }
        match type_ {
            Type::Ref(reference) => {
                note_region(shape, out, reference.region(), variance);
                let target = if reference.is_mutable() {
                    Variance::Invariant
                } else {
                    variance
                };
                self.field_variances(reference.target(), target, shape, out, estimates)?;
            }
            Type::Pointer(pointer) => {
                let target = if pointer.is_mutable() {
                    Variance::Invariant
                } else {
                    variance
                };
                self.field_variances(pointer.target(), target, shape, out, estimates)?;
            }
            Type::Tuple(tuple) => {
                for field in tuple.fields() {
                    self.field_variances(field, variance, shape, out, estimates)?;
                }
            }
            Type::Array(array) => {
                self.field_variances(array.item(), variance, shape, out, estimates)?
            }
            Type::Slice(slice) => {
                self.field_variances(slice.item(), variance, shape, out, estimates)?
            }
            Type::Fn(fn_) => {
                for argument in fn_.arguments() {
                    self.field_variances(argument, variance.flipped(), shape, out, estimates)?;
                }
                self.field_variances(fn_.return_type(), variance, shape, out, estimates)?;
            }
            Type::Struct(_) | Type::Enum(_) | Type::Union(_) => {
                let Some((path, values, captures)) = adt_parts(type_) else {
                    return Ok(());
                };
                let inner = self.estimate(type_, path, estimates)?;
                for (region, inner) in captures.iter().zip(&inner.captures) {
                    if let Some(inner) = inner {
                        note_region(shape, out, region, variance.then(*inner));
                    }
                }
                for (value, inner) in values.iter().zip(&inner.parameters) {
                    let Some(inner) = inner else {
                        continue;
                    };
                    let variance = variance.then(*inner);
                    match value {
                        ParameterValue::Region(region) => {
                            note_region(shape, out, region.region(), variance);
                        }
                        ParameterValue::Type(value) => {
                            self.field_variances(value, variance, shape, out, estimates)?;
                        }
                        ParameterValue::Const(_) => {}
                    }
                }
            }
            Type::Parameter(parameter) => {
                let index = shape.parameters.iter().position(|declared| match declared {
                    Parameter::Type(declared) => declared == parameter,
                    Parameter::Lifetime(_) | Parameter::Const(_) => false,
                });
                if let Some(index) = index {
                    join(&mut out.parameters[index], variance);
                }
            }
            // What a trait makes of its arguments is not to be seen from here, so whatever
            // is in these has to stay exactly what it is.
            Type::Dyn(_) | Type::AssociatedType(_) | Type::Closure(_) => {
                for inner in type_.all_inner_types() {
                    match inner {
                        // The lifetime of the trait object itself is how long what is
                        // in it lives, which can be taken for less.
                        Type::Dyn(dyn_) => {
                            let variance = if std::ptr::eq(inner, type_) {
                                variance
                            } else {
                                Variance::Invariant
                            };
                            note_region(shape, out, dyn_.region(), variance);
                        }
                        Type::Ref(reference) => {
                            note_region(shape, out, reference.region(), Variance::Invariant)
                        }
                        Type::Struct(_) | Type::Enum(_) | Type::Union(_) => {
                            for region in adt_regions(inner) {
                                note_region(shape, out, region, Variance::Invariant);
                            }
                        }
                        Type::Parameter(_) => {
                            let variance = Variance::Invariant;
                            self.field_variances(inner, variance, shape, out, estimates)?;
                        }
                        _ => {}
                    }
                }
            }
            Type::Numeric(_) | Type::Str | Type::Never => {}
            Type::Infer | Type::Unknown(_) => bail!(
                ErrorLevel::Detailed,
                "borrow check met a field whose declared type is not known"
            ),
        }
        Ok(())
    }
}

impl PlaceTypes<'_> {
    /// The types of all the fields of a value of type `type_`, in every variant it has.
    pub fn field_types(&self, type_: &Type) -> Result<Vec<Type>> {
        let Some((path, _, _)) = adt_parts(type_) else {
            bail!(unsupported(format_args!("the fields of `{type_}`")));
        };
        let shape = self.adts.shape(type_, path)?;
        let mut fields = Vec::new();
        for (variant, declared) in shape.variants.iter().enumerate() {
            for index in 0..declared.len() {
                fields.push(self.field(type_, variant, index)?);
            }
        }
        Ok(fields)
    }

    /// What `type_` being a type at all says about its regions, as `(longer, shorter)`
    /// pairs: what a reference points at outlives the reference, and a struct, enum or
    /// union brings the bounds it is declared with and those of its fields.
    ///
    /// The body of a function takes these as given for the types of its signature.
    pub fn implied_outlives(
        &self,
        type_: &Type,
        out: &mut Vec<(RegionVid, RegionVid)>,
    ) -> Result<()> {
        self.add_implied_outlives(type_, &mut Vec::new(), out)
    }

    fn add_implied_outlives(
        &self,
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
                    let shape = self.adts.shape(inner, path)?;
                    let (mut named, arguments) =
                        instantiation(&shape, values, regions, self.static_region);
                    let level = ErrorLevel::Detailed;
                    let definitions = self.adts.definitions;
                    let declared = definitions.scope_bounds(path, self.knowns, level)?;
                    for bound in declared.items() {
                        match bound {
                            Bound::Region {
                                longer, shorter, ..
                            } => {
                                if let (Some(longer), Some(shorter)) =
                                    (named.get(longer), named.get(shorter))
                                {
                                    out.push((*longer, *shorter));
                                }
                            }
                            Bound::Type {
                                type_: bounded,
                                requirements,
                                ..
                            } => {
                                let outlives = requirements.iter();
                                for shorter in outlives.filter_map(Requirement::as_outlives) {
                                    let Some(shorter) = named.get(shorter).copied() else {
                                        continue;
                                    };
                                    let bounded = Instantiate::new(
                                        &self.vids, &self.adts, &mut named, &arguments,
                                    )
                                    .try_map_type(bounded)?;
                                    let longer = regions_in(&bounded);
                                    out.extend(longer.into_iter().map(|longer| (longer, shorter)));
                                }
                            }
                            Bound::AssociatedType { .. } => {}
                        }
                    }
                    let fields = self.field_types(inner)?;
                    in_progress.push(path.clone());
                    for field in &fields {
                        self.add_implied_outlives(field, in_progress, out)?;
                    }
                    in_progress.pop();
                }
                _ => {}
            }
        }
        Ok(())
    }
}

/// What the lifetimes and the type parameters of a declaration stand for in a type made
/// from it, which has the generic arguments `values`, and `captures` for the lifetimes of
/// its captures if it is a closure.
fn instantiation(
    shape: &Shape,
    values: &[ParameterValue],
    captures: &[Region],
    static_region: RegionVid,
) -> (HashMap<Region, RegionVid>, HashMap<TypeParameter, Type>) {
    let mut named = HashMap::from([(Region::Static, static_region)]);
    for (name, region) in shape.captures.iter().zip(captures) {
        if let Some(vid) = as_vid(region) {
            named.insert(name.clone(), vid);
        }
    }
    let mut arguments = HashMap::new();
    for (parameter, value) in shape.parameters.iter().zip(values) {
        match (parameter, value) {
            (Parameter::Lifetime(parameter), ParameterValue::Region(region)) => {
                if let Some(vid) = as_vid(region.region()) {
                    named.insert(Region::Param(parameter.clone()), vid);
                }
            }
            (Parameter::Type(parameter), ParameterValue::Type(value)) => {
                arguments.insert(parameter.clone(), value.clone());
            }
            _ => {}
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
