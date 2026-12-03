use {
    crate::ScopePath,
    serde::{Deserialize, Serialize},
    std::{
        fmt::{self, Debug, Formatter},
        sync::{Arc, LazyLock},
    },
};

/// Unique identifier of a package (current crate or dependency crate),
/// as provided by cargo.
///
/// Examples:
/// * `"https://github.com/rust-lang/crates.io-index#bitflags@1.0.4"`
/// * `"file:///path/to/my-package#0.1.0"`
///
/// The strings live behind an `Arc` because [`ScopePath`] embeds a `PackageId` by value and
/// derives every path from `self.clone()`. Only a handful of distinct ids exist in a process,
/// so copying their text on each derivation was pure waste -- 15% of startup.
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct PackageId(#[serde(with = "serde_rc")] Arc<PackageIdData>);

/// The owned form, and the serialized one: the wire format predates the `Arc` and does not
/// change with it.
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
struct PackageIdData {
    id: String,
    display: String,
}

impl Debug for PackageId {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.debug_struct("PackageId")
            .field("id", &self.0.id)
            .field("display", &self.0.display)
            .finish()
    }
}

impl From<PackageIdData> for PackageId {
    fn from(data: PackageIdData) -> Self {
        PackageId(Arc::new(data))
    }
}

impl From<PackageId> for PackageIdData {
    fn from(id: PackageId) -> Self {
        PackageIdData {
            id: id.0.id.clone(),
            display: id.0.display.clone(),
        }
    }
}

pub static DEFAULT_PACKAGE_ID: LazyLock<PackageId> =
    LazyLock::new(|| PackageId::new("rintr://default".into(), "crate".into()));

/// Language prelude items do not belong to any crate's namespace (not even the `core` crate).
/// It's not possible to refer to them directly using an absolute path like `::u32`.
/// (Core provides `::core::primitive::u32`, but it's just a reexport). Thus, we consider them
/// to reside in a virtual package of their own.
pub static LANGUAGE_PRELUDE_PACKAGE_ID: LazyLock<PackageId> =
    LazyLock::new(|| PackageId::new("rintr://lang".into(), "".into()));
pub static CORE_PACKAGE_ID: LazyLock<PackageId> =
    LazyLock::new(|| PackageId::new("rintr://core".into(), "core".into()));
pub static ALLOC_PACKAGE_ID: LazyLock<PackageId> =
    LazyLock::new(|| PackageId::new("rintr://alloc".into(), "alloc".into()));
pub static STD_PACKAGE_ID: LazyLock<PackageId> =
    LazyLock::new(|| PackageId::new("rintr://std".into(), "std".into()));

impl PackageId {
    pub fn new(id: String, display: String) -> Self {
        PackageId(Arc::new(PackageIdData { id, display }))
    }

    pub fn id(&self) -> &str {
        &self.0.id
    }

    pub fn display(&self) -> &str {
        &self.0.display
    }

    pub fn new_ephemeral(crate_name: &str) -> Self {
        Self::new(format!("rintr://ephemeral/{crate_name}"), crate_name.into())
    }

    /// Whether this is one of the packages every program is built on: the language prelude,
    /// `core` or `alloc`.
    pub fn is_base(&self) -> bool {
        [
            &*LANGUAGE_PRELUDE_PACKAGE_ID,
            &*CORE_PACKAGE_ID,
            &*ALLOC_PACKAGE_ID,
        ]
        .contains(&self)
    }

    pub fn root_scope_path(&self) -> ScopePath {
        ScopePath::new_package_root(self.clone())
    }
}
