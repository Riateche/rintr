//! Trait object types: `dyn Trait`.

use {
    crate::{
        PackageId, bail,
        definitions::{SubstitutionContext, TraitInstance, TraitPath},
        error::{ErrorLevel, Result},
        execution::MemoryRef,
        packages::Definitions,
        type_::{Region, RegionSlot, Type},
    },
    itertools::Itertools,
    serde::{Deserialize, Serialize},
    std::fmt::{self, Display},
    syn::Ident,
};

/// One associated type of one trait, as a trait object's binding names it.
///
/// The declaring trait is part of the identity rather than the name alone, because a trait
/// and its supertrait can each declare an associated type called `A`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct AssociatedTypeKey {
    trait_path: TraitPath,
    ident: Ident,
}

impl AssociatedTypeKey {
    pub fn new(trait_path: TraitPath, ident: Ident) -> Self {
        Self { trait_path, ident }
    }

    pub fn trait_path(&self) -> &TraitPath {
        &self.trait_path
    }

    pub fn ident(&self) -> &Ident {
        &self.ident
    }

    /// Orders two keys canonically, so that one trait object has one spelling.
    fn sort_key(&self) -> (String, String) {
        (self.trait_path.to_string(), self.ident.to_string())
    }
}

impl Display for AssociatedTypeKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "`{}` of trait `{}`", self.ident, self.trait_path)
    }
}

/// A trait object: `dyn Trait`, `dyn Iterator<Item = u8> + Send + 'static`.
///
/// Only the principal trait, the associated type bindings and the lifetime bound are kept.
/// Auto traits are dropped: they add no vtable slot, and nothing the interpreter can observe
/// distinguishes `dyn Trait` from `dyn Trait + Send`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct DynType {
    trait_: TraitInstance,
    /// The `Item = u8` of `dyn Iterator<Item = u8>`, with every name already resolved to the
    /// trait that declares it.
    ///
    /// Keys and values are parallel vectors rather than pairs so that the values are one
    /// contiguous `&[Type]` for [`Type::inner_type_slices`]. Sorted, so that two spellings
    /// of the same trait object are the same type.
    binding_keys: Vec<AssociatedTypeKey>,
    binding_values: Vec<Type>,
    /// How long whatever is behind the trait object lives: the `'a` of `dyn Trait + 'a`.
    /// It takes no part in comparing or hashing the type: see [`RegionSlot`].
    region: RegionSlot,
}

impl DynType {
    /// `bindings` is taken in any order. Resolving each name to its declaring trait, and
    /// rejecting one that names nothing or is given twice, is
    /// [`resolve_trait_object`](crate::definitions::resolve_trait_object)'s job -- which is
    /// the only way a `DynType` is built.
    pub fn new(
        trait_: TraitInstance,
        bindings: impl IntoIterator<Item = (AssociatedTypeKey, Type)>,
    ) -> Self {
        let (binding_keys, binding_values) = bindings
            .into_iter()
            .sorted_by_key(|(key, _)| key.sort_key())
            .unzip();
        Self {
            trait_,
            binding_keys,
            binding_values,
            region: RegionSlot::new(Region::ObjectDefault),
        }
    }

    pub fn with_region(mut self, region: Region) -> Self {
        self.region = RegionSlot::new(region);
        self
    }

    pub fn region(&self) -> &Region {
        self.region.region()
    }

    pub fn trait_(&self) -> &TraitInstance {
        &self.trait_
    }

    pub fn binding_values(&self) -> &[Type] {
        &self.binding_values
    }

    pub fn bindings(&self) -> impl Iterator<Item = (&AssociatedTypeKey, &Type)> {
        self.binding_keys.iter().zip(&self.binding_values)
    }

    /// The type the trait object fixed for one associated type.
    pub fn binding(&self, key: &AssociatedTypeKey) -> Option<&Type> {
        let index = self.binding_keys.iter().position(|found| found == key)?;
        self.binding_values.get(index)
    }

    /// Whether the trait object still mentions a generic parameter, in its trait's arguments
    /// or in a binding, and so has no single vtable yet.
    pub fn has_params(&self) -> bool {
        self.trait_.has_type_params() || self.binding_values.iter().any(Type::has_params)
    }

    pub fn owner_package(&self) -> &PackageId {
        self.trait_
            .trait_()
            .trait_path()
            .parent_scope_path
            .package_id()
    }

    pub fn description_for_error(&self) -> String {
        format!("trait object `{}`", self)
    }

    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        Ok(Self {
            trait_: self.trait_.substitute_params(context)?,
            binding_keys: self.binding_keys.clone(),
            binding_values: self
                .binding_values
                .iter()
                .map(|value| value.substitute_params(context))
                .collect::<Result<Vec<_>>>()?,
            region: RegionSlot::new(context.mapping.substitute_region(self.region())),
        })
    }

    /// Never called: following a pointer to a trait object produces a place typed as the
    /// concrete type the vtable records, not as `dyn Trait`.
    /// See [`load_pointee`](crate::type_::load_pointee).
    pub fn display_value(&self, _memory: &MemoryRef, _context: Definitions<'_>) -> Result<String> {
        bail!(
            ErrorLevel::Detailed,
            "cannot display `{self}`: a trait object place should carry its concrete type"
        )
    }
}

impl Display for DynType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "dyn {}", self.trait_.trait_().trait_path())?;
        let params = self.trait_.params().iter().map(|param| param.to_string());
        // The associated type's declaring trait is not displayed.
        let bindings = self
            .bindings()
            .map(|(key, value)| format!("{} = {value}", key.ident()));
        let arguments = params.chain(bindings).collect_vec();
        if !arguments.is_empty() {
            write!(f, "<{}>", arguments.iter().format(", "))?;
        }
        Ok(())
    }
}
