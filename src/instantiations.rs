//! Definitions with their type arguments applied, memoized per instantiation.
//!
//! Deliberately not part of [`PackageCaches`](crate::package::PackageCaches). A
//! `PackageCaches` entry is keyed by a [`ScopePath`](crate::ScopePath) the owning package
//! declared, so dropping a package drops every entry that could name it. An *instantiation*
//! key names types from several packages at once -- `Option<default::Foo>` belongs to neither
//! `core` nor the default package -- and there is no principled home for it in either. Keys
//! are therefore global, and the whole store is dropped whenever the set of loaded packages
//! changes.

use {
    crate::{
        cache::Memo,
        definitions::{EnumDefinition, Knowns, StructDefinition},
        error::ErrorLevel,
        type_::{EnumType, StructType},
    },
    std::fmt,
    tracing::debug,
};

// Substantiation cache keys:
pub type StructInstantiation = (StructType, Knowns, ErrorLevel);
pub type EnumInstantiation = (EnumType, Knowns, ErrorLevel);

/// Every memoized instantiation, for all packages together.
///
/// Lives on [`InterpreterContext`](crate::context::InterpreterContext) and is reached through
/// the [`Definitions`](crate::packages::Definitions) handle.
#[derive(Debug, Default)]
pub struct Instantiations {
    pub structs: Memo<StructInstantiation, StructDefinition>,
    pub enums: Memo<EnumInstantiation, EnumDefinition>,
}

impl Instantiations {
    /// Drop every memoized instantiation.
    ///
    /// Keys are global (see the module docs), so an entry can outlive the package it names.
    /// Nothing tracks which entries those are, and refilling is cheap.
    ///
    /// Call this whenever the set of loaded packages or the definitions in it change.
    /// **Add new memos to this method**, or they will
    /// silently survive an invalidation.
    pub fn clear(&self) {
        debug!("dropping memoized instantiations -- {self}");
        let Self { structs, enums } = self;
        structs.clear();
        enums.clear();
    }
}

impl fmt::Display for Instantiations {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "structs: {}, enums: {}",
            self.structs.len(),
            self.enums.len()
        )
    }
}
