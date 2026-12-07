//! Regions of the types in a body: giving each reference one of its own, and saying how the
//! regions of two types have to relate when a value of one is used as the other.

use {
    crate::{
        Error, ErrorLevel, Result, ScopePath, bail,
        borrow_check::{
            adt::{Adts, adt_parts, adt_regions},
            unsupported,
        },
        definitions::ParameterValue,
        infer::{TryTypeMap, erase_regions},
        type_::{FnType, RefType, Region, RegionVid, Type, TypeParameter},
    },
    std::{
        cell::{Cell, RefCell},
        collections::{HashMap, HashSet},
        mem::replace,
    },
};

/// The source of fresh region variables for one run of the checker.
#[derive(Default)]
pub struct RegionVids {
    count: Cell<u32>,
    /// The regions of the lifetimes that are left out in the arguments of a function
    /// pointer type that is declared somewhere: `fn(&u32)` is `for<'a> fn(&'a u32)`, and
    /// whoever calls such a pointer chooses the lifetime anew every time.
    higher_ranked: RefCell<HashSet<RegionVid>>,
}

impl RegionVids {
    pub fn fresh(&self) -> RegionVid {
        let vid = RegionVid(self.count.get());
        self.count.set(vid.0 + 1);
        vid
    }

    /// Whether the region is one a function pointer type is declared to take any lifetime
    /// for.
    pub fn is_higher_ranked(&self, vid: RegionVid) -> bool {
        self.higher_ranked.borrow().contains(&vid)
    }

    pub fn mark_higher_ranked(&self, vid: RegionVid) {
        self.higher_ranked.borrow_mut().insert(vid);
    }

    /// `type_` with a fresh region variable for every lifetime: of each reference, and each
    /// lifetime argument of a struct, enum or union.
    ///
    /// Whatever regions the type came with are not kept: nothing before the checker gives
    /// them a meaning it could rely on.
    pub fn renumber(&self, adts: &Adts<'_>, type_: &Type) -> Result<Type> {
        Renumber { vids: self, adts }.try_map_type(type_)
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
    /// Whether what is being turned is an argument of a function pointer type.
    in_fn_arguments: bool,
    /// The regions made for lifetimes that are left out, if they are being noted.
    elided: Option<Vec<RegionVid>>,
    /// The region of the reference that the type being turned is right behind.
    behind: Option<RegionVid>,
}

impl<'a, 'b> Instantiate<'a, 'b> {
    pub fn new(
        vids: &'a RegionVids,
        adts: &'a Adts<'b>,
        named: &'a mut HashMap<Region, RegionVid>,
        arguments: &'a HashMap<TypeParameter, Type>,
    ) -> Self {
        Self {
            vids,
            adts,
            named,
            arguments,
            in_fn_arguments: false,
            elided: None,
            behind: None,
        }
    }

    /// `type_` turned, and the regions made for the lifetimes that are left out in it.
    pub fn noting_elided(&mut self, type_: &Type) -> Result<(Type, Vec<RegionVid>)> {
        self.elided = Some(Vec::new());
        let type_ = self.try_map_type(type_);
        let elided = self.elided.take().unwrap_or_default();
        Ok((type_?, elided))
    }
}

impl TryTypeMap for Instantiate<'_, '_> {
    type Error = Error;

    fn try_map_type(&mut self, type_: &Type) -> Result<Type> {
        let behind = self.behind.take();
        match type_ {
            Type::Parameter(parameter) => Ok(match self.arguments.get(parameter) {
                Some(argument) => argument.clone(),
                None => type_.clone(),
            }),
            Type::Ref(reference) => {
                let region = self.try_map_region(reference.region())?;
                self.behind = as_vid(&region);
                let target = self.try_map_type(reference.target())?;
                Ok(RefType::new(target, reference.is_mutable())
                    .with_region(region)
                    .into())
            }
            Type::Dyn(dyn_) => {
                if dyn_.region() == &Region::ObjectDefault {
                    self.behind = behind;
                }
                let adts = self.adts;
                adts.map_parts(self, type_)
            }
            Type::Fn(function) => {
                let outer = replace(&mut self.in_fn_arguments, true);
                let arguments = function
                    .arguments()
                    .iter()
                    .map(|argument| self.try_map_type(argument))
                    .collect::<Result<Vec<_>>>()?;
                self.in_fn_arguments = false;
                let return_type = self.try_map_type(function.return_type())?;
                self.in_fn_arguments = outer;
                Ok(FnType::new(arguments, return_type)
                    .with_unsafe(function.is_unsafe())
                    .into())
            }
            _ => {
                let adts = self.adts;
                adts.map_parts(self, type_)
            }
        }
    }

    fn try_map_region(&mut self, region: &Region) -> Result<Region> {
        let vid = match region {
            // Nothing says what it is, so it is related to nothing. In an argument of a
            // function pointer it is for the caller of the pointer to choose.
            Region::Erased | Region::Var(_) => {
                let vid = self.vids.fresh();
                if self.in_fn_arguments && region == &Region::Erased {
                    self.vids.mark_higher_ranked(vid);
                }
                if let Some(elided) = &mut self.elided {
                    elided.push(vid);
                }
                vid
            }
            Region::ObjectDefault => object_default(self.behind.take(), self.named, self.vids),
            region => match self.named.get(region) {
                Some(vid) => *vid,
                None => {
                    let vid = self.vids.fresh();
                    self.named.insert(region.clone(), vid);
                    vid
                }
            },
        };
        Ok(Region::Var(vid))
    }
}

/// Turns a type that is written in the body into one of the checker's: in a `let`, after
/// an `as`, between the angle brackets of a path, for an argument of a closure.
///
/// A lifetime that is named there is `'static` or one that is declared around the body,
/// and becomes the region of that lifetime. Every other one becomes a region of its own:
/// it was left out, or it came with a type that was written somewhere else, where its
/// lifetimes mean something else. That goes for a trait object with no lifetime as well:
/// most of these types are worked out and not written, and say nothing by leaving it out.
pub struct Written<'a, 'b> {
    pub vids: &'a RegionVids,
    pub adts: &'a Adts<'b>,
    /// The variable of each lifetime the body cannot choose that was met so far.
    pub named: &'a mut HashMap<Region, RegionVid>,
    /// Where the body is declared.
    pub scope_path: &'a ScopePath,
}

impl TryTypeMap for Written<'_, '_> {
    type Error = Error;

    fn try_map_type(&mut self, type_: &Type) -> Result<Type> {
        let adts = self.adts;
        adts.map_parts(self, type_)
    }

    fn try_map_region(&mut self, region: &Region) -> Result<Region> {
        let is_in_scope = match region {
            Region::Static => true,
            Region::Param(parameter) => parameter
                .declaration_scope_path()
                .is_ancestor_of(self.scope_path),
            Region::Erased
            | Region::ObjectDefault
            | Region::Anon(_)
            | Region::Bound(_)
            | Region::Var(_) => false,
        };
        let vid = if is_in_scope {
            *self
                .named
                .entry(region.clone())
                .or_insert_with(|| self.vids.fresh())
        } else {
            self.vids.fresh()
        };
        Ok(Region::Var(vid))
    }
}

/// The region of a trait object that is written without a lifetime: the one of the
/// reference it is right behind, and `'static` anywhere else.
fn object_default(
    behind: Option<RegionVid>,
    named: &mut HashMap<Region, RegionVid>,
    vids: &RegionVids,
) -> RegionVid {
    match behind {
        Some(behind) => behind,
        None => *named.entry(Region::Static).or_insert_with(|| vids.fresh()),
    }
}

struct Renumber<'a, 'b> {
    vids: &'a RegionVids,
    adts: &'a Adts<'b>,
}

impl TryTypeMap for Renumber<'_, '_> {
    type Error = Error;

    fn try_map_type(&mut self, type_: &Type) -> Result<Type> {
        let adts = self.adts;
        adts.map_parts(self, type_)
    }

    fn try_map_region(&mut self, _region: &Region) -> Result<Region> {
        Ok(Region::Var(self.vids.fresh()))
    }
}

/// Turns every lifetime of a type into one region.
pub struct AllTheSame<'a, 'b> {
    pub adts: &'a Adts<'b>,
    pub region: RegionVid,
}

impl TryTypeMap for AllTheSame<'_, '_> {
    type Error = Error;

    fn try_map_type(&mut self, type_: &Type) -> Result<Type> {
        let adts = self.adts;
        adts.map_parts(self, type_)
    }

    fn try_map_region(&mut self, _region: &Region) -> Result<Region> {
        Ok(Region::Var(self.region))
    }
}

/// `type_` with every region erased.
///
/// Anything that is handed to the rest of the interpreter goes through this first. Types
/// compare equal whatever their regions are, so a cache keyed by a type would keep the
/// region variables of whichever body asked first and hand them to every other one.
pub fn erase(type_: &Type) -> Type {
    erase_regions(type_)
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
            Type::Dyn(dyn_) => {
                regions.extend(as_vid(dyn_.region()));
                let arguments = dyn_.trait_().params().iter();
                let arguments = arguments.filter_map(ParameterValue::as_region);
                regions.extend(arguments.filter_map(as_vid));
            }
            _ => regions.extend(adt_regions(inner).filter_map(as_vid)),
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

/// What using a value of one type as another asks of their regions.
#[derive(Default)]
pub struct Relations {
    /// `(longer, shorter)`: everything borrowed for `longer` is also borrowed for `shorter`.
    pub pairs: Vec<(RegionVid, RegionVid)>,
    /// Those of `pairs` that can be between the lifetimes two function pointers take:
    /// they are in the arguments of a function pointer type, or go the other way round
    /// than the value does, which only an argument of a function pointer makes them do.
    pub pointer_pairs: Vec<(RegionVid, RegionVid)>,
    in_fn_arguments: bool,
}

/// Collect what using a value of type `from` as one of type `to` asks of their regions.
///
/// The two types are the same type as far as type checking goes. Where they still differ in
/// shape -- one of them is not resolved as far as the other -- and there are regions on
/// either side, nothing says what they ask of each other, which is an error.
pub fn relate(
    adts: &Adts<'_>,
    from: &Type,
    to: &Type,
    variance: Variance,
    out: &mut Relations,
) -> Result<()> {
    match (from, to) {
        // There is never a value of this type to be used as anything.
        (Type::Never, _) => Ok(()),
        (Type::Infer | Type::Unknown(_), _) | (_, Type::Infer | Type::Unknown(_)) => bail!(
            ErrorLevel::Detailed,
            "borrow check met a value of type `{from}` used as `{to}`, one of which is not known"
        ),
        (Type::Ref(from), Type::Ref(to)) => {
            relate_regions(from.region(), to.region(), variance, out)?;
            // What is behind a `&mut` can be replaced through it, so it has to be exactly
            // what both sides say it is.
            let target_variance = if from.is_mutable() && to.is_mutable() {
                Variance::Invariant
            } else {
                variance
            };
            relate(adts, from.target(), to.target(), target_variance, out)
        }
        (Type::Pointer(from), Type::Pointer(to)) => {
            let target_variance = if from.is_mutable() || to.is_mutable() {
                Variance::Invariant
            } else {
                variance
            };
            relate(adts, from.target(), to.target(), target_variance, out)
        }
        (Type::Tuple(from_), Type::Tuple(to_)) => {
            if from_.fields().len() != to_.fields().len() {
                return mismatch(from, to);
            }
            relate_all(adts, from_.fields(), to_.fields(), variance, out)
        }
        (Type::Array(from), Type::Array(to)) => relate(adts, from.item(), to.item(), variance, out),
        (Type::Slice(from), Type::Slice(to)) => relate(adts, from.item(), to.item(), variance, out),
        // An array is used as a slice behind a reference or a pointer that is unsized.
        (Type::Array(from), Type::Slice(to)) => relate(adts, from.item(), to.item(), variance, out),
        (Type::Struct(from_), Type::Struct(to_)) => {
            if from_.struct_scope_path() != to_.struct_scope_path() {
                return mismatch(from, to);
            }
            relate_arguments(adts, from, to, variance, out)
        }
        (Type::Enum(from_), Type::Enum(to_)) => {
            if from_.enum_scope_path() != to_.enum_scope_path() {
                return mismatch(from, to);
            }
            relate_arguments(adts, from, to, variance, out)
        }
        (Type::Union(from_), Type::Union(to_)) => {
            if from_.union_scope_path() != to_.union_scope_path() {
                return mismatch(from, to);
            }
            relate_arguments(adts, from, to, variance, out)
        }
        (Type::Fn(from_), Type::Fn(to_)) => {
            if from_.arguments().len() != to_.arguments().len() {
                return mismatch(from, to);
            }
            let outer = replace(&mut out.in_fn_arguments, true);
            relate_all(
                adts,
                from_.arguments(),
                to_.arguments(),
                variance.flipped(),
                out,
            )?;
            out.in_fn_arguments = false;
            relate(adts, from_.return_type(), to_.return_type(), variance, out)?;
            out.in_fn_arguments = outer;
            Ok(())
        }
        (Type::Dyn(from_), Type::Dyn(to_)) => {
            if from_.trait_().trait_().trait_path() != to_.trait_().trait_().trait_path()
                || from_.trait_().params().len() != to_.trait_().params().len()
                || from_.binding_values().len() != to_.binding_values().len()
            {
                return mismatch(from, to);
            }
            // What is behind the trait object lives at least as long as it is said to.
            relate_regions(from_.region(), to_.region(), variance, out)?;
            let values = from_.trait_().params().iter().zip(to_.trait_().params());
            for (from, to) in values {
                match (from, to) {
                    (ParameterValue::Type(from), ParameterValue::Type(to)) => {
                        relate(adts, from, to, Variance::Invariant, out)?;
                    }
                    (ParameterValue::Region(from), ParameterValue::Region(to)) => {
                        relate_regions(from.region(), to.region(), Variance::Invariant, out)?;
                    }
                    _ => {}
                }
            }
            relate_all(
                adts,
                from_.binding_values(),
                to_.binding_values(),
                Variance::Invariant,
                out,
            )
        }
        // An associated type that nothing decides is only ever the same as itself, and
        // nothing says how it uses what it is made from.
        (Type::AssociatedType(from_), Type::AssociatedType(to_)) => {
            if from != to {
                return mismatch(from, to);
            }
            let invariant = Variance::Invariant;
            relate(adts, from_.self_type(), to_.self_type(), invariant, out)?;
            let values = from_.trait_().params().iter().zip(to_.trait_().params());
            for (from, to) in values {
                if let (ParameterValue::Type(from), ParameterValue::Type(to)) = (from, to) {
                    relate(adts, from, to, invariant, out)?;
                }
            }
            Ok(())
        }
        // These have no parts that are related one by one. Two of them that are the same
        // type and hold no lifetime ask for nothing.
        (
            Type::Numeric(_)
            | Type::Str
            | Type::Parameter(_)
            | Type::AssociatedType(_)
            | Type::Closure(_),
            _,
        )
        | (
            Type::Ref(_)
            | Type::Pointer(_)
            | Type::Tuple(_)
            | Type::Array(_)
            | Type::Slice(_)
            | Type::Struct(_)
            | Type::Enum(_)
            | Type::Union(_)
            | Type::Fn(_)
            | Type::Dyn(_),
            _,
        ) => mismatch(from, to),
    }
}

/// Two types that cannot be related part by part. That is nothing to worry about if neither
/// has a region in it.
fn mismatch(from: &Type, to: &Type) -> Result<()> {
    if regions_in(from).is_empty() && regions_in(to).is_empty() {
        return Ok(());
    }
    Err(unsupported(format_args!(
        "a value of type `{from}` used as `{to}`"
    )))
}

/// Relate two lists of types of the same length, each to the one at its position.
fn relate_all(
    adts: &Adts<'_>,
    from: &[Type],
    to: &[Type],
    variance: Variance,
    out: &mut Relations,
) -> Result<()> {
    for (from, to) in from.iter().zip(to) {
        relate(adts, from, to, variance, out)?;
    }
    Ok(())
}

/// Relate the lifetime arguments and the type arguments of two types that are the same
/// struct, enum or union, each the way the declaration uses it.
fn relate_arguments(
    adts: &Adts<'_>,
    from: &Type,
    to: &Type,
    variance: Variance,
    out: &mut Relations,
) -> Result<()> {
    let (Some((_, from_values, from_captures)), Some((_, to_values, to_captures))) =
        (adt_parts(from), adt_parts(to))
    else {
        return Ok(());
    };
    let variances = adts.variances(from)?;
    if from_captures.len() != variances.captures.len()
        || to_captures.len() != variances.captures.len()
        || from_values.len() != variances.parameters.len()
        || to_values.len() != variances.parameters.len()
    {
        bail!(
            ErrorLevel::Detailed,
            "borrow check met `{from}` used as `{to}`, whose arguments are not the ones the \
             type is declared with"
        );
    }
    let captures = from_captures.iter().zip(to_captures);
    for ((from, to), inner) in captures.zip(&variances.captures) {
        relate_regions(from, to, variance.then(*inner), out)?;
    }
    let values = from_values.iter().zip(to_values);
    for ((from, to), inner) in values.zip(&variances.parameters) {
        let variance = variance.then(*inner);
        match (from, to) {
            (ParameterValue::Region(from), ParameterValue::Region(to)) => {
                relate_regions(from.region(), to.region(), variance, out)?;
            }
            (ParameterValue::Type(from), ParameterValue::Type(to)) => {
                relate(adts, from, to, variance, out)?;
            }
            _ => {}
        }
    }
    Ok(())
}

fn relate_regions(
    from: &Region,
    to: &Region,
    variance: Variance,
    out: &mut Relations,
) -> Result<()> {
    let (Some(from), Some(to)) = (as_vid(from), as_vid(to)) else {
        bail!(unsupported("a lifetime that the checker gave no region"));
    };
    let pairs: &[(RegionVid, RegionVid)] = match variance {
        Variance::Covariant => &[(from, to)],
        Variance::Contravariant => &[(to, from)],
        Variance::Invariant => &[(from, to), (to, from)],
    };
    out.pairs.extend(pairs);
    if out.in_fn_arguments || variance != Variance::Covariant {
        out.pointer_pairs.extend(pairs);
    }
    Ok(())
}
