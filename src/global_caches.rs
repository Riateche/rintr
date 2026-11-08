//! Definitions with their type arguments applied, memoized per instantiation.
//!
//! Deliberately not part of [`PackageCaches`](crate::package::PackageCaches). A
//! `PackageCaches` entry is keyed by a [`ScopePath`](crate::ScopePath) the owning package
//! declared, so dropping a package drops every entry that could name it. An *instantiation*
//! key names types from several packages at once -- `Option<default::Foo>` belongs to neither
//! `core` nor the default package -- and there is no principled home for it in either. Keys
//! are therefore global.
//!
//! Adding a package leaves the store alone: a lookup only consults the packages that own the
//! types and traits it names, so a new package cannot change the answer to a question that
//! does not name it. A load itself works with a private store (see
//! [`InterpreterContext::instantiations`](crate::context::InterpreterContext::instantiations)).
//! The whole store is dropped when a package is removed or an existing one changes.

use {
    crate::{
        cache::{Cache, CycleProtectedCache},
        definitions::{
            ConstDefinition, ConstParameterValue, EnumDefinition, FunctionDefinition,
            ParameterValue, ResolvedTraitImpl, StructDefinition, TraitDefinition, TraitInstance,
            TraitPath, UnionDefinition,
        },
        error::ErrorDetail,
        execution::{self, OwnedMemoryBuffer},
        layout::MemoryLayout,
        scope_path::ScopePath,
        type_::{DynType, EnumType, StructType, Type, UnionType},
        vtable::{Vtable, VtableLayout},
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
    /// Which impl is instantiated. Overlapping impls -- specialization, as in
    /// `SpecExtend` -- can instantiate to the same type and trait instance.
    pub impl_scope_path: Option<ScopePath>,
    pub type_: Type,
    pub trait_instance: TraitInstance,
}

/// An owned [`TraitRequest`](crate::packages::TraitRequest), for use in a cache key.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum TraitRequestKey {
    Instance(TraitInstance),
    Partial(TraitInstance),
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

/// One anonymous const argument: an array length, or a const generic argument that is
/// neither a literal nor a bare const parameter.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ConstArgument {
    pub scope_path: ScopePath,
    /// Hashed and compared by structure -- `syn`'s `Hash`/`Eq` ignore spans -- so the same
    /// expression written twice in one scope is one entry, while two expansions of one macro
    /// stay distinct. `Span` is not `Hash`, so a positional key was never available.
    pub expr: Arc<syn::Expr>,
    /// The type the argument has to produce. `fn f(a: [u8; 1 + 1], b: S<{1 + 1}>)` with
    /// `struct S<const N: u8>` is one expression in one scope with two different values.
    pub type_: Type,
}

/// One concrete vtable: the type that was erased, seen as one trait object.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct VtableKey {
    pub type_: Type,
    pub dyn_: DynType,
}

/// Value of a `core::panic::Location`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SourceLocation {
    pub file: Arc<str>,
    pub line: u32,
    pub column: u32,
}

/// Instantiation, resolved items, static memory fragments, and other caches
/// shared across all packages.
///
/// Lives on [`InterpreterContext`](crate::context::InterpreterContext) and is reached through
/// the [`Definitions`](crate::packages::Definitions) handle.
#[derive(Debug, Default)]
pub struct GlobalCaches {
    pub structs: Cache<StructType, StructDefinition>,
    pub enums: Cache<EnumType, EnumDefinition>,
    pub unions: Cache<UnionType, UnionDefinition>,
    pub traits: Cache<TraitInstance, TraitDefinition>,
    /// The traits a `dyn Trait` carries: the principal trait, then its supertraits.
    ///
    /// Like `traits` above, the caller's knowns are not in the key. Elaborating the
    /// supertraits substitutes the trait's own bound list without verifying it, so the
    /// caller's knowns cannot decide what comes out.
    pub dyn_traits: Cache<TraitInstance, Arc<Vec<TraitInstance>>>,
    /// Whether each trait object type is dyn-compatible.
    ///
    /// Memoized because the check is re-run on every parse of the type, and a type is parsed
    /// once per round of body analysis -- and because the check recurses: `Error::source`
    /// returns `Option<&dyn Error>`, so verifying `dyn Error` verifies `dyn Error`.
    pub dyn_compatibility: Cache<DynType, ()>,
    /// Which vtable slot each method of a trait object occupies.
    pub vtable_layouts: Cache<DynType, Arc<VtableLayout>>,
    /// The filled vtables, kept alive for the life of the interpreter so that a trait object
    /// an interpreted value holds stays usable -- the same reason `const_values` is kept.
    pub vtables: Cache<VtableKey, Arc<Vtable>>,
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
    /// The value of each anonymous const argument.
    ///
    /// Not in [`PackageCaches`](crate::package::PackageCaches), even though the key names
    /// only the declaring package: the value does not. `[u8; size_of::<String>()]` is a
    /// number that depends on `alloc`'s layout for `String`, and only this store is dropped
    /// when the set of loaded packages changes.
    ///
    /// Cycle-protected rather than a plain [`Cache`]: `struct S([u8; size_of::<S>()])`
    /// reaches this entry again while computing it. Unlike `Cache` it has no partial-epoch
    /// guard, so a value computed while a partially published definition was in view would be
    /// memoized for good -- the same exposure `PackageCaches::const_bodies` already carries.
    pub const_arg_values: CycleProtectedCache<ConstArgument, ConstParameterValue>,
    pub memory_layouts: Cache<Type, Option<Arc<MemoryLayout>>>,
    /// `drop_in_place` for each type.
    pub drop_code: Cache<Type, FunctionDefinition>,
    pub byte_literals: Cache<Vec<u8>, Arc<OwnedMemoryBuffer>>,
    /// `core::panic::Location` values, persisted here to provide
    /// a `&'static Location` to the caller.
    pub caller_locations: Cache<SourceLocation, Arc<OwnedMemoryBuffer>>,
}

impl GlobalCaches {
    /// Clear the global cache.
    ///
    /// Keys are global, so an entry can outlive the package it names.
    /// Nothing tracks which entries those are, and refilling is cheap.
    ///
    /// Call this whenever a package is removed or the definitions of a published package change.
    /// **Add new memos to this method**, or they will
    /// silently survive an invalidation.
    pub fn clear(&self) {
        debug!("dropping memoized instantiations -- {self}");
        let Self {
            structs,
            enums,
            unions,
            traits,
            dyn_traits,
            dyn_compatibility,
            vtable_layouts,
            vtables,
            trait_impls,
            trait_impl_queries,
            functions,
            consts,
            function_bodies: bodies,
            const_bodies,
            const_values,
            const_arg_values,
            memory_layouts,
            drop_code,
            byte_literals: _,
            caller_locations: _,
        } = self;
        structs.clear();
        enums.clear();
        unions.clear();
        traits.clear();
        dyn_traits.clear();
        dyn_compatibility.clear();
        vtable_layouts.clear();
        vtables.clear();
        trait_impls.clear();
        trait_impl_queries.clear();
        functions.clear();
        consts.clear();
        bodies.clear();
        const_bodies.clear();
        const_values.clear();
        const_arg_values.clear();
        memory_layouts.clear();
        drop_code.clear();
    }
}

impl GlobalCaches {
    /// Move the memos that [`Self::clear`] keeps alive into `target`, dropping the rest.
    ///
    /// For the private store a package load works with: anything interpreted memory may point
    /// into has to outlive it.
    pub fn move_retained_into(self, target: &GlobalCaches) {
        self.clear();
        let Self {
            byte_literals,
            caller_locations,
            ..
        } = self;
        byte_literals.move_into(&target.byte_literals);
        caller_locations.move_into(&target.caller_locations);
    }
}

impl fmt::Display for GlobalCaches {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "structs: {}, enums: {}, unions: {}, traits: {}, dyn traits: {}, \
             dyn compatibility: {}, vtable layouts: {}, trait impls: {}, trait impl queries: {}, \
             bodies: {}, const bodies: {}, const values: {}, const arg values: {}, \
             memory layouts: {}",
            self.structs.len(),
            self.enums.len(),
            self.unions.len(),
            self.traits.len(),
            self.dyn_traits.len(),
            self.dyn_compatibility.len(),
            self.vtable_layouts.len(),
            self.trait_impls.len(),
            self.trait_impl_queries.len(),
            self.function_bodies.len(),
            self.const_bodies.len(),
            self.const_values.len(),
            self.const_arg_values.len(),
            self.memory_layouts.len(),
        )
    }
}
