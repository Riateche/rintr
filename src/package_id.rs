use {
    crate::ScopePath,
    serde::{Deserialize, Serialize},
    std::sync::LazyLock,
};

/// Unique identifier of a package (current crate or dependency crate),
/// as provided by cargo.
///
/// Examples:
/// * `"https://github.com/rust-lang/crates.io-index#bitflags@1.0.4"`
/// * `"file:///path/to/my-package#0.1.0"`
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct PackageId {
    id: String,
    display: String,
}

pub static DEFAULT_PACKAGE_ID: LazyLock<PackageId> = LazyLock::new(|| PackageId {
    id: "rintr://default".into(),
    display: "crate".into(),
});

/// Language prelude items do not belong to any crate's namespace (not even the `core` crate).
/// It's not possible to refer to them directly using an absolute path like `::u32`.
/// (Core provides `::core::primitive::u32`, but it's just a reexport). Thus, we consider them
/// to reside in a virtual package of their own.
pub static LANGUAGE_PRELUDE_PACKAGE_ID: LazyLock<PackageId> = LazyLock::new(|| PackageId {
    id: "rintr://lang".into(),
    display: "".into(),
});
pub static CORE_PACKAGE_ID: LazyLock<PackageId> = LazyLock::new(|| PackageId {
    id: "rintr://core".into(),
    display: "core".into(),
});
pub static ALLOC_PACKAGE_ID: LazyLock<PackageId> = LazyLock::new(|| PackageId {
    id: "rintr://alloc".into(),
    display: "alloc".into(),
});
pub static STD_PACKAGE_ID: LazyLock<PackageId> = LazyLock::new(|| PackageId {
    id: "rintr://std".into(),
    display: "std".into(),
});

impl PackageId {
    #[allow(dead_code)]
    pub fn new(id: String, display: String) -> Self {
        Self { id, display }
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    pub fn display(&self) -> &str {
        &self.display
    }

    pub fn new_ephemeral(crate_name: &str) -> Self {
        Self::new(format!("rintr://ephemeral/{crate_name}"), crate_name.into())
    }

    pub fn root_scope_path(&self) -> ScopePath {
        ScopePath::new_package_root(self.clone())
    }
}
