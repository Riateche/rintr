use {
    crate::{
        PackageId,
        definitions::SubstitutionContext,
        error::Result,
        execution::MemoryRef,
        packages::Definitions,
        type_::{Region, RegionSlot, Type, load_pointee},
    },
    serde::{Deserialize, Serialize},
    std::fmt::{self, Display},
};

/// A shared (`&T`) or mutable (`&mut T`) reference.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct RefType {
    /// The lifetime. It takes no part in comparing or hashing the type: see [`RegionSlot`].
    region: RegionSlot,
    target: Box<Type>,
    is_mutable: bool,
}

impl RefType {
    /// A reference with an erased lifetime.
    pub fn new(target: Type, is_mutable: bool) -> Self {
        Self {
            region: RegionSlot::default(),
            target: Box::new(target),
            is_mutable,
        }
    }

    pub fn with_region(mut self, region: Region) -> Self {
        self.region = RegionSlot::new(region);
        self
    }

    pub fn region(&self) -> &Region {
        self.region.region()
    }

    pub fn target(&self) -> &Type {
        &self.target
    }

    pub fn is_mutable(&self) -> bool {
        self.is_mutable
    }

    pub fn owner_package(&self) -> &PackageId {
        self.target.owner_package()
    }

    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        Ok(
            Self::new(self.target.substitute_params(context)?, self.is_mutable)
                .with_region(context.mapping.substitute_region(self.region())),
        )
    }

    pub fn description_for_error(&self) -> String {
        format!("type `{}`", self)
    }

    pub fn display_value(&self, memory: &MemoryRef, context: Definitions<'_>) -> Result<String> {
        // Note: `display_value` is not supported for `[T]`.
        // For slices, `load_pointee` returns `[T; N]` type with known length,
        // so it's more suitable for displaying.
        let (target_memory, target) = load_pointee(memory, &self.target, context)?;
        target.display_value(&target_memory, context)
    }
}

impl Display for RefType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.is_mutable {
            write!(f, "&mut {}", self.target)
        } else {
            write!(f, "&{}", self.target)
        }
    }
}
