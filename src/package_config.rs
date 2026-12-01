use {
    crate::{PackageId, context::Digest},
    serde::{Deserialize, Serialize},
    std::collections::BTreeMap,
    syn::Ident,
};

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct PackageConfig {
    pub package_id: PackageId,
    pub crate_name: Ident,
    pub overflow_checks: bool,
    pub test: bool,
    // We need BTreeMap for stable hash.
    pub dependencies: BTreeMap<String, PackageDependencyConfig>,
    // TODO: edition, features, env, ...
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct PackageDependencyConfig {
    pub package_id: PackageId,
    pub digest: Option<Digest>,
    /// Whether the dependency can be named without an `extern crate` item.
    ///
    /// False for the crates `rustc` only makes available on request, like `alloc`: paths
    /// into them resolve once `extern crate alloc;` is written at the crate root.
    pub in_extern_prelude: bool,
}

impl PackageDependencyConfig {
    /// The same dependency, reachable only through an `extern crate` item.
    pub fn without_extern_prelude(mut self) -> Self {
        self.in_extern_prelude = false;
        self
    }
}
