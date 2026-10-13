//! `static` items.

use {
    crate::{ScopePath, scoped},
    serde::{Deserialize, Serialize},
    std::sync::Arc,
};

#[derive(derive_more::Debug, Serialize, Deserialize)]
struct StaticItemInner {
    parent_scope_path: ScopePath,
    #[serde(with = "serde_rc")]
    #[debug(skip)]
    item: Arc<syn::ItemStatic>,
    /// The initializer, as built by scope initialization.
    #[allow(dead_code, reason = "statics are not evaluated yet")]
    #[serde(with = "serde_rc")]
    body: Arc<scoped::Expr>,
    // definition and value - coming soon
}

/// Type namespace item corresponding to a `static`.
///
/// `StaticItem` is created and registered during scope initialization phase.
/// It can be used later at execution stage to obtain a `StaticDefinition` (coming soon).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StaticItem(#[serde(with = "serde_rc")] Arc<StaticItemInner>);

impl PartialEq for StaticItem {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl StaticItem {
    pub fn new(parent_scope_path: ScopePath, item: syn::ItemStatic, body: scoped::Expr) -> Self {
        Self(Arc::new(StaticItemInner {
            parent_scope_path,
            item: Arc::new(item),
            body: Arc::new(body),
        }))
    }

    #[expect(dead_code)]
    pub fn parent_scope_path(&self) -> &ScopePath {
        &self.0.parent_scope_path
    }

    pub fn item(&self) -> &syn::ItemStatic {
        &self.0.item
    }
}
