use {
    crate::{method::Method, scope::PackageId, trait_::TraitImpl, type_::Type},
    std::collections::HashMap,
};

/// Package-related interpreter state.
pub struct Package {
    #[expect(dead_code)]
    pub id: PackageId,
    /// Methods declared within this package.
    /// The key is `(receiver_type, ident)`.
    /// Methods can only be declared for a receiver type
    /// that belongs to the current package.
    pub methods: HashMap<(Type, String), Method>,
    /// Trait implementations contained within this package.
    /// The key is the type that implements the trait.
    /// Trait implementations follow the orphan rule:
    /// either the trait or at least one of the types
    /// in the implementation is defined in the current crate.
    /// See [docs](https://doc.rust-lang.org/reference/items/implementations.html)
    /// for more specific rules.
    pub trait_impls: HashMap<Type, Vec<TraitImpl>>,
    // TODO: maybe move scopes here?
}

impl Package {
    pub fn new(id: PackageId) -> Self {
        Self {
            id,
            methods: HashMap::new(),
            trait_impls: HashMap::new(),
        }
    }
}
