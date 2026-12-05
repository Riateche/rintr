//! Regions of the types in a body: giving each reference one of its own, and saying how the
//! regions of two types have to relate when a value of one is used as the other.

use {
    crate::{
        borrow_check::adt::{Adts, adt_regions},
        definitions::ParameterValue,
        infer::TypeMap,
        type_::{Region, RegionVid, Type, TypeParameter},
    },
    std::{cell::Cell, collections::HashMap},
};

/// The source of fresh region variables for one run of the checker.
#[derive(Default)]
pub struct RegionVids {
    count: Cell<u32>,
}

impl RegionVids {
    pub fn fresh(&self) -> RegionVid {
        let vid = RegionVid(self.count.get());
        self.count.set(vid.0 + 1);
        vid
    }

    /// `type_` with a fresh region variable for every lifetime: of each reference, and each
    /// lifetime argument of a struct, enum or union.
    ///
    /// Whatever regions the type came with are not kept: nothing before the checker gives
    /// them a meaning it could rely on.
    pub fn renumber(&self, adts: &Adts<'_>, type_: &Type) -> Type {
        Renumber { vids: self, adts }.map_type(type_)
    }
}

/// Turns a declared type into one of the checker's: every lifetime it names becomes a region
/// variable, the same one wherever the same lifetime is named, and every type parameter in
/// `arguments` becomes what it stands for.
///
/// Used for the signature of the body being checked, where `named` collects the lifetimes
/// of the signature, which the body has to take as given. For the signature of a function
/// the body calls, where it is a table made for that one call: the caller chooses the
/// lifetimes anew every time. And for the type of a field, where it holds the lifetime
/// arguments of the type the field is in.
pub struct Instantiate<'a, 'b> {
    pub vids: &'a RegionVids,
    pub adts: &'a Adts<'b>,
    /// The variable of each lifetime met so far.
    pub named: &'a mut HashMap<Region, RegionVid>,
    /// The types to put in place of type parameters. Their regions are kept as they are.
    pub arguments: &'a HashMap<TypeParameter, Type>,
}

impl TypeMap for Instantiate<'_, '_> {
    fn map_type(&mut self, type_: &Type) -> Type {
        match type_ {
            Type::Parameter(parameter) => match self.arguments.get(parameter) {
                Some(argument) => argument.clone(),
                None => type_.clone(),
            },
            _ => {
                let adts = self.adts;
                adts.map_parts(self, type_)
            }
        }
    }

    fn map_region(&mut self, region: &Region) -> Region {
        let vid = match region {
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
        Region::Var(vid)
    }
}

struct Renumber<'a, 'b> {
    vids: &'a RegionVids,
    adts: &'a Adts<'b>,
}

impl TypeMap for Renumber<'_, '_> {
    fn map_type(&mut self, type_: &Type) -> Type {
        let adts = self.adts;
        adts.map_parts(self, type_)
    }

    fn map_region(&mut self, _region: &Region) -> Region {
        Region::Var(self.vids.fresh())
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
        self.map_parts(type_)
    }

    fn map_region(&mut self, _region: &Region) -> Region {
        Region::Erased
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
    let mut regions = Vec::new();
    for inner in type_.all_inner_types() {
        match inner {
            Type::Ref(reference) => regions.extend(as_vid(reference.region())),
            _ => regions.extend(adt_regions(inner).into_iter().flatten().filter_map(as_vid)),
        }
    }
    regions
}

pub fn as_vid(region: &Region) -> Option<RegionVid> {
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
    pub fn flipped(self) -> Self {
        match self {
            Variance::Covariant => Variance::Contravariant,
            Variance::Contravariant => Variance::Covariant,
            Variance::Invariant => Variance::Invariant,
        }
    }

    /// The variance of a part that has the variance `inner` in a whole of this variance.
    pub fn then(self, inner: Self) -> Self {
        match self {
            Variance::Covariant => inner,
            Variance::Contravariant => inner.flipped(),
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
pub fn relate(
    adts: &Adts<'_>,
    from: &Type,
    to: &Type,
    variance: Variance,
    out: &mut Vec<(RegionVid, RegionVid)>,
) {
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
            relate(adts, from.target(), to.target(), target_variance, out);
        }
        (Type::Pointer(from), Type::Pointer(to)) => {
            relate(adts, from.target(), to.target(), Variance::Invariant, out);
        }
        (Type::Tuple(from), Type::Tuple(to)) => {
            relate_all(adts, from.fields(), to.fields(), variance, out);
        }
        (Type::Array(from), Type::Array(to)) => relate(adts, from.item(), to.item(), variance, out),
        (Type::Slice(from), Type::Slice(to)) => relate(adts, from.item(), to.item(), variance, out),
        (Type::Array(from), Type::Slice(to)) => relate(adts, from.item(), to.item(), variance, out),
        // Every type parameter is taken as covariant. Some are not, and treating those as
        // covariant asks for less than it should.
        (Type::Struct(from_), Type::Struct(to_)) => {
            if from_.struct_scope_path() == to_.struct_scope_path() {
                relate_lifetimes(adts, from, to, variance, out);
                relate_values(adts, from_.params(), to_.params(), variance, out);
            }
        }
        (Type::Enum(from_), Type::Enum(to_)) => {
            if from_.enum_scope_path() == to_.enum_scope_path() {
                relate_lifetimes(adts, from, to, variance, out);
                relate_values(adts, from_.params(), to_.params(), variance, out);
            }
        }
        (Type::Union(from_), Type::Union(to_)) => {
            if from_.union_scope_path() == to_.union_scope_path() {
                relate_lifetimes(adts, from, to, variance, out);
                relate_values(adts, from_.params(), to_.params(), variance, out);
            }
        }
        (Type::Fn(from), Type::Fn(to)) => {
            relate_all(
                adts,
                from.arguments(),
                to.arguments(),
                variance.flipped(),
                out,
            );
            relate(adts, from.return_type(), to.return_type(), variance, out);
        }
        (Type::Dyn(from), Type::Dyn(to)) => {
            if from.trait_().trait_().trait_path() == to.trait_().trait_().trait_path() {
                let invariant = Variance::Invariant;
                relate_values(
                    adts,
                    from.trait_().params(),
                    to.trait_().params(),
                    invariant,
                    out,
                );
                relate_all(
                    adts,
                    from.binding_values(),
                    to.binding_values(),
                    invariant,
                    out,
                );
            }
        }
        _ => {}
    }
}

fn relate_all(
    adts: &Adts<'_>,
    from: &[Type],
    to: &[Type],
    variance: Variance,
    out: &mut Vec<(RegionVid, RegionVid)>,
) {
    if from.len() != to.len() {
        return;
    }
    for (from, to) in from.iter().zip(to) {
        relate(adts, from, to, variance, out);
    }
}

fn relate_values(
    adts: &Adts<'_>,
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
            relate(adts, from, to, variance, out);
        }
    }
}

/// Relate the lifetime arguments of two types that are the same struct, enum or union.
fn relate_lifetimes(
    adts: &Adts<'_>,
    from: &Type,
    to: &Type,
    variance: Variance,
    out: &mut Vec<(RegionVid, RegionVid)>,
) {
    let (Some(from_regions), Some(to_regions)) = (adt_regions(from), adt_regions(to)) else {
        return;
    };
    let variances = adts.variances(from);
    for ((from, to), inner) in from_regions.iter().zip(to_regions).zip(variances.iter()) {
        if let (Some(from), Some(to), Some(inner)) = (as_vid(from), as_vid(to), inner) {
            relate_regions(from, to, variance.then(*inner), out);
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
