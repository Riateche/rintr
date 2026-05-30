use {
    crate::{method::Method, scope::PackageId, type_::Type},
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
    // TODO: maybe move scopes here?
}

impl Package {
    pub fn new(id: PackageId) -> Self {
        Self {
            id,
            methods: HashMap::new(),
        }
    }
}
