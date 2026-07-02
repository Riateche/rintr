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
}
