//! Regions: what a lifetime is to the borrow checker.

use {
    serde::{Deserialize, Serialize, Serializer},
    std::hash::{Hash, Hasher},
};

/// The lifetime of a reference.
///
/// Only the borrow checker uses this. Type inference, trait selection and execution treat two
/// types that differ in their regions as the same type: see [`RegionSlot`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[allow(dead_code)] // Most variants are only built by the borrow checker.
pub enum Region {
    /// Nothing is known: the lifetime was not written, or was not kept.
    #[default]
    Erased,
    /// `'static`
    Static,
    /// A lifetime elided in a function signature, numbered by its position among the inputs.
    Anon(u32),
    /// A lifetime bound by a `for<'a>`, numbered by its position in that binder.
    Bound(u32),
    /// A region the borrow checker is solving for. It only has meaning within one run of the
    /// checker on one body.
    Var(RegionVid),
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
#[derive(Debug, Clone, Copy, Default, Deserialize)]
#[serde(transparent)]
pub struct RegionSlot(Region);

impl RegionSlot {
    pub fn new(region: Region) -> Self {
        Self(region)
    }

    pub fn region(self) -> Region {
        self.0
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
        let region = match self.0 {
            Region::Var(_) => Region::Erased,
            region => region,
        };
        region.serialize(serializer)
    }
}

#[cfg(test)]
mod tests {
    use {
        super::*,
        crate::type_::{RefType, Type},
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
        assert_eq!(reference.region(), Region::Var(RegionVid(3)));
        assert_ne!(reference.region(), Region::Erased);
    }

    #[test]
    fn region_variable_is_serialized_as_erased() {
        let round_trip = |region| {
            let bytes = postcard::to_stdvec(&RegionSlot::new(region)).unwrap();
            postcard::from_bytes::<RegionSlot>(&bytes).unwrap().region()
        };
        assert_eq!(round_trip(Region::Var(RegionVid(3))), Region::Erased);
        assert_eq!(round_trip(Region::Anon(2)), Region::Anon(2));
        assert_eq!(round_trip(Region::Static), Region::Static);
    }
}
