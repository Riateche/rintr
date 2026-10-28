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
        cache::{Cache, CycleProtectedCache},
        definitions::{
            ConstDefinition, EnumDefinition, FunctionDefinition, ParameterValue, ResolvedTraitImpl,
            StructDefinition, TraitDefinition, TraitInstance, TraitPath, UnionDefinition,
        },
        error::ErrorDetail,
        execution::{self, OwnedMemoryBuffer},
        layout::MemoryLayout,
        scope_path::ScopePath,
        type_::{EnumType, StructType, Type, UnionType},
    },
    std::{fmt, sync::Arc},
    syn::Ident,
    tracing::debug,
};

// Substantiation cache keys. None of them carries the caller's `Knowns`: an item's contents are
// substituted under the item's own knowns, so a caller's knowns decides only whether the item's
// bounds verify, never what comes out.

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct TraitImplInstantiation {
    pub type_: Type,
    pub trait_instance: TraitInstance,
}

/// An owned [`TraitRequest`](crate::packages::TraitRequest), for use in a cache key.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum TraitRequestKey {
    Instance(TraitInstance),
    Path(TraitPath),
}

/// The question `trait_impls` answers, as opposed to the impl it resolves to.
///
/// Unlike the keys above this one belongs to a lookup rather than to a substitution, so the
/// note about knowns does not apply: whether a candidate's bounds verify does depend on the
/// caller's knowns. Only a query made under empty knowns is cached under this key.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct TraitImplQuery {
    pub type_: Type,
    pub trait_: TraitRequestKey,
    /// Whether the search was made with [`Definitions::with_strict_bounds`]: the two modes
    /// answer differently, so they cannot share an entry.
    pub strict_bounds: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct FunctionBodyInstantiation {
    pub fn_scope_path: ScopePath,
    pub params: Vec<ParameterValue>,
    pub impl_params: Vec<ParameterValue>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ConstBodyInstantiation {
    pub parent_scope_path: ScopePath,
    pub ident: Ident,
    pub impl_params: Vec<ParameterValue>,
}

/// Value of a `core::panic::Location`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SourceLocation {
    pub file: Arc<str>,
    pub line: u32,
    pub column: u32,
}

/// Every memoized instantiation, for all packages together.
///
/// Lives on [`InterpreterContext`](crate::context::InterpreterContext) and is reached through
/// the [`Definitions`](crate::packages::Definitions) handle.
#[derive(Debug, Default)]
pub struct Instantiations {
    pub structs: Cache<StructType, StructDefinition>,
    pub enums: Cache<EnumType, EnumDefinition>,
    pub unions: Cache<UnionType, UnionDefinition>,
    pub traits: Cache<TraitInstance, TraitDefinition>,
    /// Cycle-protected: substituting an impl's items verifies their bounds, and proving one
    /// can ask for this very instantiation again. See
    /// [`ResolvedTraitImpl::substitute_params`].
    pub trait_impls: CycleProtectedCache<TraitImplInstantiation, ResolvedTraitImpl>,
    /// Candidate impls per lookup, with the details explaining any near-miss that was rejected.
    /// Only for lookups with empty `Knowns`.
    pub trait_impl_queries: Cache<TraitImplQuery, (Vec<ResolvedTraitImpl>, Vec<ErrorDetail>)>,
    pub functions: Cache<FunctionBodyInstantiation, FunctionDefinition>,
    pub consts: Cache<ConstBodyInstantiation, ConstDefinition>,
    pub function_bodies: Cache<FunctionBodyInstantiation, Arc<execution::Body>>,
    pub const_bodies: Cache<ConstBodyInstantiation, Arc<execution::Body>>,
    /// The evaluated value of each const, kept alive for the life of the interpreter so that
    /// anything holding a reference into it stays valid.
    pub const_values: Cache<ConstDefinition, Arc<OwnedMemoryBuffer>>,
    pub memory_layouts: Cache<Type, Option<Arc<MemoryLayout>>>,
    /// `drop_in_place` for each type.
    pub drop_code: Cache<Type, FunctionDefinition>,
    pub byte_literals: Cache<Vec<u8>, Arc<OwnedMemoryBuffer>>,
    /// `core::panic::Location` values, persisted here to provide
    /// a `&'static Location` to the caller.
    pub caller_locations: Cache<SourceLocation, Arc<OwnedMemoryBuffer>>,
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
            unions,
            traits,
            trait_impls,
            trait_impl_queries,
            functions,
            consts,
            function_bodies: bodies,
            const_bodies,
            const_values,
            memory_layouts,
            drop_code,
            byte_literals: _,
            caller_locations: _,
        } = self;
        structs.clear();
        enums.clear();
        unions.clear();
        traits.clear();
        trait_impls.clear();
        trait_impl_queries.clear();
        functions.clear();
        consts.clear();
        bodies.clear();
        const_bodies.clear();
        const_values.clear();
        memory_layouts.clear();
        drop_code.clear();
    }
}

impl fmt::Display for Instantiations {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "structs: {}, enums: {}, unions: {}, traits: {}, trait impls: {}, trait impl queries: {}, \
             bodies: {}, const bodies: {}, const values: {}, memory layouts: {}",
            self.structs.len(),
            self.enums.len(),
            self.unions.len(),
            self.traits.len(),
            self.trait_impls.len(),
            self.trait_impl_queries.len(),
            self.function_bodies.len(),
            self.const_bodies.len(),
            self.const_values.len(),
            self.memory_layouts.len(),
        )
    }
}
