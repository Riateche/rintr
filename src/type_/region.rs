//! Regions: what a lifetime is to the borrow checker.

use {
    crate::ScopePath,
    serde::{Deserialize, Serialize, Serializer},
    std::{
        fmt::{self, Display, Formatter},
        hash::{Hash, Hasher},
        sync::Arc,
    },
    syn::Ident,
};

/// A lifetime: of a reference or a trait object, or a lifetime argument of an item.
///
/// Only the borrow checker uses this. Type inference, trait selection and execution treat two
/// types that differ in their regions as the same type: see [`RegionSlot`].
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[allow(dead_code)] // Some variants are not built yet.
pub enum Region {
    /// Nothing is known: the lifetime was not written, or was not kept.
    #[default]
    Erased,
    /// The lifetime of a trait object that is written without one: `dyn Trait`. It is the
    /// lifetime of the reference the trait object is behind, as in `&'a dyn Trait`, and
    /// `'static` anywhere else.
    ObjectDefault,
    /// `'static`
    Static,
    /// A lifetime parameter that is in scope: `'a`.
    Param(LifetimeParameter),
    /// A lifetime elided in a function signature, numbered by its position among the inputs.
    Anon(u32),
    /// A lifetime bound by a `for<'a>`, numbered by its position in that binder.
    Bound(u32),
    /// A region the borrow checker is solving for. It only has meaning within one run of the
    /// checker on one body.
    Var(RegionVid),
}

impl Display for Region {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Region::Static => write!(f, "'static"),
            Region::Param(param) => write!(f, "'{}", param.ident()),
            Region::Erased | Region::ObjectDefault | Region::Anon(_) | Region::Bound(_) => {
                write!(f, "'_")
            }
            Region::Var(vid) => write!(f, "'?{}", vid.0),
        }
    }
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
struct LifetimeParameterInner {
    /// The scope that declares the parameter: a function, an impl, a struct, a trait.
    declaration_scope_path: ScopePath,
    /// The name without the quote: `a` for `'a`.
    ident: Ident,
    /// Whether the parameter is declared `#[may_dangle]`.
    may_dangle: bool,
}

/// A lifetime parameter, declared in angle brackets like a type parameter: `fn f<'a>`.
///
/// Compared by identity, as a [`TypeParameter`](crate::type_::TypeParameter) is: two
/// parameters called `'a` in different items have nothing to do with each other.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LifetimeParameter(#[serde(with = "serde_rc")] Arc<LifetimeParameterInner>);

impl LifetimeParameter {
    pub fn new(declaration_scope_path: ScopePath, ident: Ident, may_dangle: bool) -> Self {
        Self(Arc::new(LifetimeParameterInner {
            declaration_scope_path,
            ident,
            may_dangle,
        }))
    }

    /// Whether the parameter is declared `#[may_dangle]`: the `Drop` implementation it is
    /// declared in promises not to use what is borrowed for it.
    pub fn may_dangle(&self) -> bool {
        self.0.may_dangle
    }

    pub fn ident(&self) -> &Ident {
        &self.0.ident
    }

    pub fn declaration_scope_path(&self) -> &ScopePath {
        &self.0.declaration_scope_path
    }
}

impl PartialEq for LifetimeParameter {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for LifetimeParameter {}

impl Hash for LifetimeParameter {
    fn hash<H: Hasher>(&self, state: &mut H) {
        Arc::as_ptr(&self.0).hash(state);
    }
}

/// The number of a [`Region::Var`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct RegionVid(pub u32);

/// The place of a [`Region`] inside a type.
///
/// All slots compare equal and hash alike, whatever region they hold. That makes a type's
/// derived equality and hash ignore regions, which is what everything except the borrow
/// checker wants: `&'a T` and `&'b T` unify, share impls, and are the same key in a map.
/// The borrow checker reads the region out and compares that.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(transparent)]
pub struct RegionSlot(Region);

impl RegionSlot {
    pub fn new(region: Region) -> Self {
        Self(region)
    }

    pub fn region(&self) -> &Region {
        &self.0
    }
}

impl PartialEq for RegionSlot {
    fn eq(&self, _other: &Self) -> bool {
        true
    }
}

impl Eq for RegionSlot {}

impl Hash for RegionSlot {
    fn hash<H: Hasher>(&self, _state: &mut H) {}
}

impl Serialize for RegionSlot {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        // A region variable means nothing outside the run of the checker that made it.
        match &self.0 {
            Region::Var(_) => Region::Erased.serialize(serializer),
            region => region.serialize(serializer),
        }
    }
}

/// The lifetimes of what a closure captures, which the type of the closure has no
/// parameters for. Only the borrow checker gives a closure type these: anywhere else there
/// are none.
///
/// Like a [`RegionSlot`], it compares equal to any other and hashes like any other, however
/// many regions either holds.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(transparent)]
pub struct RegionSlots(Vec<Region>);

impl RegionSlots {
    pub fn new(regions: Vec<Region>) -> Self {
        Self(regions)
    }

    pub fn regions(&self) -> &[Region] {
        &self.0
    }
}

impl PartialEq for RegionSlots {
    fn eq(&self, _other: &Self) -> bool {
        true
    }
}

impl Eq for RegionSlots {}

impl Hash for RegionSlots {
    fn hash<H: Hasher>(&self, _state: &mut H) {}
}

impl Serialize for RegionSlots {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        // As for a single slot: a region variable is not kept.
        serializer.collect_seq(self.0.iter().map(|region| match region {
            Region::Var(_) => &Region::Erased,
            region => region,
        }))
    }
}

#[cfg(test)]
mod tests {
    use {
        super::*,
        crate::{
            definitions::ParameterValue,
            type_::{RefType, StructType, Type},
        },
        std::collections::HashSet,
    };

    fn reference(region: Region) -> Type {
        RefType::new(Type::U8, false).with_region(region).into()
    }

    #[test]
    fn types_differing_in_regions_are_the_same_type() {
        let erased = reference(Region::Erased);
        let static_ = reference(Region::Static);
        assert_eq!(erased, static_);
        let set: HashSet<Type> = [erased, static_.clone()].into_iter().collect();
        assert_eq!(set.len(), 1);
        assert_eq!(static_.to_string(), "&u8");
    }

    #[test]
    fn region_is_kept_and_readable() {
        let Type::Ref(reference) = reference(Region::Var(RegionVid(3))) else {
            unreachable!()
        };
        assert_eq!(reference.region(), &Region::Var(RegionVid(3)));
        assert_ne!(reference.region(), &Region::Erased);
    }

    #[test]
    fn types_differing_in_lifetime_arguments_are_the_same_type() {
        let path = ScopePath::new_package_root(crate::CORE_PACKAGE_ID.clone());
        let struct_type = |region: Region| -> Type {
            StructType::new(path.clone(), vec![ParameterValue::region(region)]).into()
        };
        let erased = struct_type(Region::Erased);
        let static_ = struct_type(Region::Static);
        assert_eq!(erased, static_);
        let set: HashSet<Type> = [erased, static_.clone()].into_iter().collect();
        assert_eq!(set.len(), 1);
        let Type::Struct(struct_) = static_ else {
            unreachable!()
        };
        assert_eq!(struct_.params()[0].as_region(), Some(&Region::Static));
    }

    #[test]
    fn types_differing_in_capture_regions_are_the_same_type() {
        let path = ScopePath::new_package_root(crate::CORE_PACKAGE_ID.clone());
        let plain: Type = StructType::new(path.clone(), Vec::new()).into();
        let with_regions: Type = StructType::new(path, Vec::new())
            .with_capture_regions(vec![Region::Static, Region::Anon(1)])
            .into();
        assert_eq!(plain, with_regions);
        let set: HashSet<Type> = [plain, with_regions.clone()].into_iter().collect();
        assert_eq!(set.len(), 1);
        let Type::Struct(struct_) = with_regions else {
            unreachable!()
        };
        assert_eq!(struct_.capture_regions(), [Region::Static, Region::Anon(1)]);
    }

    #[test]
    fn region_variables_in_a_list_are_serialized_as_erased() {
        let slots = RegionSlots::new(vec![Region::Var(RegionVid(3)), Region::Static]);
        let bytes = postcard::to_stdvec(&slots).unwrap();
        let slots = postcard::from_bytes::<RegionSlots>(&bytes).unwrap();
        assert_eq!(slots.regions(), [Region::Erased, Region::Static]);
    }

    #[test]
    fn region_variable_is_serialized_as_erased() {
        let round_trip = |region| {
            let bytes = postcard::to_stdvec(&RegionSlot::new(region)).unwrap();
            postcard::from_bytes::<RegionSlot>(&bytes)
                .unwrap()
                .region()
                .clone()
        };
        assert_eq!(round_trip(Region::Var(RegionVid(3))), Region::Erased);
        assert_eq!(round_trip(Region::Anon(2)), Region::Anon(2));
        assert_eq!(round_trip(Region::Static), Region::Static);
    }
}
