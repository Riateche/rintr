//! Regions of the types in a body: giving each reference one of its own, and saying how the
//! regions of two types have to relate when a value of one is used as the other.

use {
    crate::{
        definitions::ParameterValue,
        infer::TypeMap,
        type_::{RefType, Region, RegionVid, Type, TypeParameter},
    },
    std::collections::HashMap,
};

/// The source of fresh region variables for one run of the checker.
#[derive(Default)]
pub struct RegionVids {
    count: u32,
}

impl RegionVids {
    pub fn fresh(&mut self) -> RegionVid {
        let vid = RegionVid(self.count);
        self.count += 1;
        vid
    }

    /// `type_` with a fresh region variable in every reference.
    ///
    /// Whatever regions the type came with are not kept: nothing before the checker gives
    /// them a meaning it could rely on.
    pub fn renumber(&mut self, type_: &Type) -> Type {
        Renumber(self).map_type(type_)
    }
}

/// Turns a declared type into one of the checker's: every lifetime it names becomes a region
/// variable, the same one wherever the same lifetime is named, and every type parameter in
/// `arguments` becomes what it stands for.
///
/// Used twice. For the signature of the body being checked, `named` collects the lifetimes
/// of the signature, which the body has to take as given. For the signature of a function
/// the body calls, it is a table made for that one call: the caller chooses the lifetimes
/// anew every time.
pub struct Instantiate<'a> {
    pub vids: &'a mut RegionVids,
    /// The variable of each lifetime met so far.
    pub named: &'a mut HashMap<Region, RegionVid>,
    /// The types to put in place of type parameters. Their regions are kept as they are.
    pub arguments: &'a HashMap<TypeParameter, Type>,
}

impl TypeMap for Instantiate<'_> {
    fn map_type(&mut self, type_: &Type) -> Type {
        match type_ {
            Type::Ref(reference) => {
                let vid = match reference.region() {
                    // Nothing says what it is, so it is related to nothing.
                    Region::Erased | Region::Var(_) => self.vids.fresh(),
                    region => match self.named.get(region) {
                        Some(vid) => *vid,
                        None => {
                            let vid = self.vids.fresh();
                            self.named.insert(region.clone(), vid);
                            vid
                        }
                    },
                };
                RefType::new(self.map_type(reference.target()), reference.is_mutable())
                    .with_region(Region::Var(vid))
                    .into()
            }
            Type::Parameter(parameter) => match self.arguments.get(parameter) {
                Some(argument) => argument.clone(),
                None => type_.clone(),
            },
            _ => self.map_parts(type_),
        }
    }
}

struct Renumber<'a>(&'a mut RegionVids);

impl TypeMap for Renumber<'_> {
    fn map_type(&mut self, type_: &Type) -> Type {
        match type_ {
            Type::Ref(reference) => {
                let region = Region::Var(self.0.fresh());
                RefType::new(self.map_type(reference.target()), reference.is_mutable())
                    .with_region(region)
                    .into()
            }
            _ => self.map_parts(type_),
        }
    }
}

/// `type_` with every region erased.
///
/// Anything that is handed to the rest of the interpreter goes through this first. Types
/// compare equal whatever their regions are, so a cache keyed by a type would keep the
/// region variables of whichever body asked first and hand them to every other one.
pub fn erase(type_: &Type) -> Type {
    Erase.map_type(type_)
}

struct Erase;

impl TypeMap for Erase {
    fn map_type(&mut self, type_: &Type) -> Type {
        match type_ {
            Type::Ref(reference) => {
                RefType::new(self.map_type(reference.target()), reference.is_mutable()).into()
            }
            _ => self.map_parts(type_),
        }
    }
}

/// The region variable of a reference type.
pub fn region_of(type_: &Type) -> Option<RegionVid> {
    match type_ {
        Type::Ref(reference) => as_vid(reference.region()),
        _ => None,
    }
}

/// The region variables anywhere in `type_`.
pub fn regions_in(type_: &Type) -> Vec<RegionVid> {
    type_.all_inner_types().filter_map(region_of).collect()
}

fn as_vid(region: &Region) -> Option<RegionVid> {
    match region {
        Region::Var(vid) => Some(*vid),
        _ => None,
    }
}

/// How the regions of a part of a type relate when the whole type is used as another.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Variance {
    /// The same way round as the whole.
    Covariant,
    /// The other way round.
    Contravariant,
    /// Both ways: the regions have to be equal.
    Invariant,
}

impl Variance {
    /// The variance of a part that is contravariant in a whole of this variance.
    fn flipped(self) -> Self {
        match self {
            Variance::Covariant => Variance::Contravariant,
            Variance::Contravariant => Variance::Covariant,
            Variance::Invariant => Variance::Invariant,
        }
    }
}

/// Collect what using a value of type `from` as one of type `to` asks of their regions, as
/// `(longer, shorter)` pairs: everything borrowed for `longer` is also borrowed for `shorter`.
///
/// The two types are the same type as far as type checking goes. Where they still differ in
/// shape -- a cast changed something, or one of them is not resolved as far as the other --
/// nothing is asked. That is the safe way to be wrong: a relation that is missing loses an
/// error, and one that should not be there makes one up.
pub fn relate(from: &Type, to: &Type, variance: Variance, out: &mut Vec<(RegionVid, RegionVid)>) {
    match (from, to) {
        (Type::Ref(from), Type::Ref(to)) => {
            if let (Some(from), Some(to)) = (as_vid(from.region()), as_vid(to.region())) {
                relate_regions(from, to, variance, out);
            }
            // What is behind a `&mut` can be replaced through it, so it has to be exactly
            // what both sides say it is.
            let target_variance = if from.is_mutable() && to.is_mutable() {
                Variance::Invariant
            } else {
                variance
            };
            relate(from.target(), to.target(), target_variance, out);
        }
        (Type::Pointer(from), Type::Pointer(to)) => {
            relate(from.target(), to.target(), Variance::Invariant, out);
        }
        (Type::Tuple(from), Type::Tuple(to)) => {
            relate_all(from.fields(), to.fields(), variance, out);
        }
        (Type::Array(from), Type::Array(to)) => relate(from.item(), to.item(), variance, out),
        (Type::Slice(from), Type::Slice(to)) => relate(from.item(), to.item(), variance, out),
        (Type::Array(from), Type::Slice(to)) => relate(from.item(), to.item(), variance, out),
        // Every parameter is taken as covariant. Some are not, and treating those as
        // covariant asks for less than it should.
        (Type::Struct(from), Type::Struct(to)) => {
            if from.struct_scope_path() == to.struct_scope_path() {
                relate_values(from.params(), to.params(), variance, out);
            }
        }
        (Type::Enum(from), Type::Enum(to)) => {
            if from.enum_scope_path() == to.enum_scope_path() {
                relate_values(from.params(), to.params(), variance, out);
            }
        }
        (Type::Union(from), Type::Union(to)) => {
            if from.union_scope_path() == to.union_scope_path() {
                relate_values(from.params(), to.params(), variance, out);
            }
        }
        (Type::Fn(from), Type::Fn(to)) => {
            relate_all(from.arguments(), to.arguments(), variance.flipped(), out);
            relate(from.return_type(), to.return_type(), variance, out);
        }
        (Type::Dyn(from), Type::Dyn(to)) => {
            if from.trait_().trait_().trait_path() == to.trait_().trait_().trait_path() {
                let invariant = Variance::Invariant;
                relate_values(from.trait_().params(), to.trait_().params(), invariant, out);
                relate_all(from.binding_values(), to.binding_values(), invariant, out);
            }
        }
        _ => {}
    }
}

fn relate_all(
    from: &[Type],
    to: &[Type],
    variance: Variance,
    out: &mut Vec<(RegionVid, RegionVid)>,
) {
    if from.len() != to.len() {
        return;
    }
    for (from, to) in from.iter().zip(to) {
        relate(from, to, variance, out);
    }
}

fn relate_values(
    from: &[ParameterValue],
    to: &[ParameterValue],
    variance: Variance,
    out: &mut Vec<(RegionVid, RegionVid)>,
) {
    if from.len() != to.len() {
        return;
    }
    for (from, to) in from.iter().zip(to) {
        if let (ParameterValue::Type(from), ParameterValue::Type(to)) = (from, to) {
            relate(from, to, variance, out);
        }
    }
}

fn relate_regions(
    from: RegionVid,
    to: RegionVid,
    variance: Variance,
    out: &mut Vec<(RegionVid, RegionVid)>,
) {
    match variance {
        Variance::Covariant => out.push((from, to)),
        Variance::Contravariant => out.push((to, from)),
        Variance::Invariant => {
            out.push((from, to));
            out.push((to, from));
        }
    }
}
