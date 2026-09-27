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
        definitions::{
            EnumDefinition, ParameterValue, ResolvedTraitImpl, StructDefinition, TraitDefinition,
            TraitInstance,
        },
        error::ErrorLevel,
        execution,
        scope_path::ScopePath,
        type_::{EnumType, StructType, Type},
    },
    std::{fmt, sync::Arc},
    syn::Ident,
    tracing::debug,
};

// Substantiation cache keys. None of them carries the caller's `Knowns`: an item's contents are
// substituted under the item's own knowns, so a caller's knowns decides only whether the item's
// bounds verify, never what comes out.
pub type StructInstantiation = (StructType, ErrorLevel);
pub type EnumInstantiation = (EnumType, ErrorLevel);
pub type TraitInstantiation = (TraitInstance, ErrorLevel);

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct TraitImplInstantiation {
    pub trait_impl: ResolvedTraitImpl,
    pub type_: Type,
    pub trait_instance: TraitInstance,
    pub error_level: ErrorLevel,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct FunctionBodyInstantiation {
    pub fn_scope_path: ScopePath,
    pub params: Vec<ParameterValue>,
    pub impl_params: Vec<ParameterValue>,
    pub error_level: ErrorLevel,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ConstBodyInstantiation {
    pub parent_scope_path: ScopePath,
    pub ident: Ident,
    pub impl_params: Vec<ParameterValue>,
    pub error_level: ErrorLevel,
}

/// Every memoized instantiation, for all packages together.
///
/// Lives on [`InterpreterContext`](crate::context::InterpreterContext) and is reached through
/// the [`Definitions`](crate::packages::Definitions) handle.
#[derive(Debug, Default)]
pub struct Instantiations {
    pub structs: Memo<StructInstantiation, StructDefinition>,
    pub enums: Memo<EnumInstantiation, EnumDefinition>,
    pub traits: Memo<TraitInstantiation, TraitDefinition>,
    pub trait_impls: Memo<TraitImplInstantiation, ResolvedTraitImpl>,
    pub function_bodies: Memo<FunctionBodyInstantiation, Arc<execution::Body>>,
    pub const_bodies: Memo<ConstBodyInstantiation, Arc<execution::Body>>,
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
        let Self {
            structs,
            enums,
            traits,
            trait_impls,
            function_bodies: bodies,
            const_bodies,
        } = self;
        structs.clear();
        enums.clear();
        traits.clear();
        trait_impls.clear();
        bodies.clear();
        const_bodies.clear();
    }
}

impl fmt::Display for Instantiations {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "structs: {}, enums: {}, traits: {}, trait impls: {}, bodies: {}, const bodies: {}",
            self.structs.len(),
            self.enums.len(),
            self.traits.len(),
            self.trait_impls.len(),
            self.function_bodies.len(),
            self.const_bodies.len()
        )
    }
}
