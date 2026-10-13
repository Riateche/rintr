use {
    crate::{
        Error, bail,
        cache::CycleProtectedCache,
        context::Digest,
        definitions::{
            Bounds, ConstDefinition, EnumDefinition, FunctionDefinition, ImplRef, InherentImpl,
            ResolvedInherentImpl, ResolvedTraitImpl, StructDefinition, TraitAliasDefinition,
            TraitDefinition, TraitImpl, TypeAliasDefinition,
        },
        error::{ErrorLevel, Result},
        execution,
        package_config::{PackageConfig, PackageDependencyConfig},
        package_id::PackageId,
        scope::{Scope, ScopeKind},
        scope_path::ScopePath,
        scoped,
        type_::TypeKey,
        type_check::{ConstBody, FunctionBody},
    },
    indexmap::{IndexMap, IndexSet},
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
    serde_rc::SerdeRc,
    std::{
        collections::{BTreeMap, btree_map},
        sync::Arc,
    },
    syn::Ident,
    tracing::error,
};

pub type FailedImpl = (SerdeRc<Arc<syn::ItemImpl>>, SerdeRc<Arc<Error>>);

#[derive(Debug, Serialize, Deserialize)]
pub struct Package {
    config: PackageConfig,
    input_digest: Option<Digest>,

    /// Scope of `lib.rs` or `main.rs` (available as `crate` within the crate itself).
    /// It contains all child scopes within.
    root_scope: Scope,
    /// Names available as `::crate_name` within this crate.
    /// In Rust 2018 or later, it's automatically populated from the list of
    /// dependencies. However, `extern crate` items can still modify it.
    extern_prelude: IndexMap<Ident, PackageId>,
    /// Inherent impls declared within this package.
    /// Each impl is inserted once per each item inside it.
    /// The key is `(TypeKey::of(receiver_type), ident)`.
    /// Methods can only be declared for a receiver type
    /// that belongs to the current package.
    impls: IndexMap<(TypeKey, String), Vec<InherentImpl>>,
    /// Trait implementations contained within this package.
    /// The key is the type that implements the trait.
    /// Trait implementations follow the orphan rule:
    /// either the trait or at least one of the types
    /// in the implementation is defined in the current crate.
    /// See [docs](https://doc.rust-lang.org/reference/items/implementations.html)
    /// for more specific rules.
    trait_impls: IndexMap<TypeKey, Vec<TraitImpl>>,
    /// Every `impl` block in this package, by the scope path of the block itself.
    ///
    /// The two registries above are keyed by type, which answers "what implements this?".
    /// This one answers "what declares this scope?" -- needed to find the generics that a
    /// method or associated type sits inside.
    impls_by_scope: IndexMap<ScopePath, ImplRef>,

    failed_impls_by_item_name: IndexMap<Ident, Vec<FailedImpl>>,
    /// Scopes in this package that declare `use` statements which have not all resolved yet.
    ///
    /// Import resolution iterates to a fixpoint. Only a scope that declares an import can make
    /// progress, so the fixpoint is driven from this set rather than by re-walking every scope in
    /// the package on each pass -- `core` has a scope per module, type, trait, impl, fn, closure,
    /// block, match arm and loop. Entries stay until all their imports resolve, so a later load
    /// that brings new items into scope still gets another chance at them.
    pending_import_scopes: IndexSet<ScopePath>,
    /// Bodies of this package's functions and consts, with the scope of every construct
    /// inside them already attached. See [`crate::scoped`].
    ///
    /// Keyed rather than nested in the items so that an `impl` method's body is reachable
    /// without going back to the `impl` block's syntax -- which is where its scope path used
    /// to be re-derived from.
    scoped_bodies: ScopedBodies,
    /// Definitions resolved so far for this package's items.
    ///
    /// Not serialized: the package cache stores the result of the eager stages only, and a
    /// definition is a lazy-stage result. It is also not always serializable -- native
    /// implementations are function pointers installed over `core`'s definitions at startup.
    #[serde(skip)]
    caches: PackageCaches,
}

/// Bodies built by scope initialization, keyed as [`PackageCaches`] keys its analysed ones:
/// a function by its own scope path, a const or enum variant by its parent scope and name.
#[derive(Debug, Default, Serialize, Deserialize)]
struct ScopedBodies {
    functions: IndexMap<ScopePath, scoped::Block>,
    consts: IndexMap<(ScopePath, Ident), scoped::Expr>,
}

/// Memoized definitions for one package's items, keyed by the item's scope path.
///
/// Consts are keyed by their parent scope and name instead, because a free-standing const
/// introduces no scope of its own.
#[derive(Debug, Default)]
pub struct PackageCaches {
    pub structs: CycleProtectedCache<ScopePath, StructDefinition>,
    pub enums: CycleProtectedCache<ScopePath, EnumDefinition>,
    pub functions: CycleProtectedCache<ScopePath, FunctionDefinition>,
    pub type_aliases: CycleProtectedCache<ScopePath, TypeAliasDefinition>,
    pub trait_aliases: CycleProtectedCache<ScopePath, TraitAliasDefinition>,
    pub consts: CycleProtectedCache<(ScopePath, Ident), ConstDefinition>,
    pub traits: CycleProtectedCache<ScopePath, TraitDefinition>,
    pub inherent_impls: CycleProtectedCache<ScopePath, ResolvedInherentImpl>,
    pub trait_impls: CycleProtectedCache<ScopePath, ResolvedTraitImpl>,
    /// Analysed bodies, in their generic form -- each call site substitutes its own type
    /// arguments into a clone.
    pub function_bodies: CycleProtectedCache<ScopePath, FunctionBody>,
    /// The same bodies, lowered. Lowering is per function, not per instantiation: a call
    /// site substitutes its type arguments into a clone of the lowered form.
    pub lowered_bodies: CycleProtectedCache<ScopePath, Arc<execution::Body>>,
    pub lowered_const_bodies: CycleProtectedCache<(ScopePath, Ident), Arc<execution::Body>>,
    pub const_bodies: CycleProtectedCache<(ScopePath, Ident), ConstBody>,
    /// Bounds declared by each scope's owner, computed on first request.
    pub bounds: CycleProtectedCache<ScopePath, Bounds>,
}

impl Package {
    pub fn new(config: PackageConfig, input_digest: Option<Digest>) -> Result<Self> {
        let root_path = ScopePath::new_package_root(config.package_id.clone());
        let root_scope = Scope::new(None, root_path.clone(), ScopeKind::PackageRoot);
        let mut extern_prelude = IndexMap::new();

        for (name, dependency) in &config.dependencies {
            let ident = Ident::new(name, Span::call_site());
            if let indexmap::map::Entry::Vacant(entry) = extern_prelude.entry(ident) {
                entry.insert(dependency.package_id.clone());
            } else {
                error!(
                    "duplicate dependency {:?} in config of package {}",
                    name,
                    config.package_id.display()
                );
            }
        }

        Ok(Self {
            config,
            input_digest,
            root_scope,
            extern_prelude,
            impls: IndexMap::new(),
            trait_impls: IndexMap::new(),
            impls_by_scope: IndexMap::new(),
            failed_impls_by_item_name: IndexMap::new(),
            pending_import_scopes: IndexSet::new(),
            scoped_bodies: ScopedBodies::default(),
            caches: PackageCaches::default(),
        })
    }

    /// Record the body scope initialization built for the function whose scope is `path`.
    pub fn add_scoped_function_body(&mut self, path: ScopePath, body: scoped::Block) {
        self.scoped_bodies.functions.insert(path, body);
    }

    /// Record the initializer scope initialization built for a const, static or enum
    /// discriminant named `ident` in `parent_scope_path`.
    pub fn add_scoped_const_body(
        &mut self,
        parent_scope_path: ScopePath,
        ident: Ident,
        body: scoped::Expr,
    ) {
        self.scoped_bodies
            .consts
            .insert((parent_scope_path, ident), body);
    }

    pub fn scoped_function_body(&self, path: &ScopePath) -> Option<&scoped::Block> {
        self.scoped_bodies.functions.get(path)
    }

    pub fn scoped_const_body(
        &self,
        parent_scope_path: &ScopePath,
        ident: &Ident,
    ) -> Option<&scoped::Expr> {
        self.scoped_bodies
            .consts
            .get(&(parent_scope_path.clone(), ident.clone()))
    }

    pub fn pending_import_scopes(&self) -> &IndexSet<ScopePath> {
        &self.pending_import_scopes
    }

    pub fn add_pending_import_scope(&mut self, scope_path: ScopePath) {
        self.pending_import_scopes.insert(scope_path);
    }

    pub fn set_pending_import_scopes(&mut self, scope_paths: IndexSet<ScopePath>) {
        self.pending_import_scopes = scope_paths;
    }

    pub fn id(&self) -> &PackageId {
        &self.config.package_id
    }

    pub fn config(&self) -> &PackageConfig {
        &self.config
    }

    pub fn caches(&self) -> &PackageCaches {
        &self.caches
    }

    pub fn root_scope(&self) -> &Scope {
        &self.root_scope
    }

    pub fn root_scope_mut(&mut self) -> &mut Scope {
        &mut self.root_scope
    }

    pub fn extern_prelude(&self) -> &IndexMap<Ident, PackageId> {
        &self.extern_prelude
    }

    pub fn extern_prelude_mut(&mut self) -> &mut IndexMap<Ident, PackageId> {
        &mut self.extern_prelude
    }

    pub fn impls(&self) -> &IndexMap<(TypeKey, String), Vec<InherentImpl>> {
        &self.impls
    }

    pub fn trait_impls(&self) -> &IndexMap<TypeKey, Vec<TraitImpl>> {
        &self.trait_impls
    }

    pub fn dependencies(&self) -> &BTreeMap<String, PackageDependencyConfig> {
        &self.config.dependencies
    }

    pub fn depends_on(&self, other: &PackageId) -> bool {
        self.config
            .dependencies
            .values()
            .any(|p| &p.package_id == other)
    }

    pub fn add_dependency(
        &mut self,
        name: &str,
        dependency: PackageDependencyConfig,
    ) -> Result<()> {
        let entry = self.config.dependencies.entry(name.into());
        let btree_map::Entry::Vacant(entry) = entry else {
            bail!(
                ErrorLevel::Detailed,
                "package {:?} already has a dependency named {:?}",
                self.config.package_id.display(),
                name
            );
        };
        entry.insert(dependency.clone());
        self.input_digest = None;

        let ident = Ident::new(name, Span::call_site());
        if let indexmap::map::Entry::Vacant(entry) = self.extern_prelude.entry(ident) {
            entry.insert(dependency.package_id.clone());
        } else {
            error!(
                "package {:?} already has an extern prelude item {:?}",
                self.config.package_id.display(),
                name
            );
        }

        Ok(())
    }

    pub fn input_digest(&self) -> Option<Digest> {
        self.input_digest
    }

    pub fn impl_by_scope(&self, scope_path: &ScopePath) -> Option<&ImplRef> {
        self.impls_by_scope.get(scope_path)
    }

    pub fn add_impl(&mut self, impl_: InherentImpl) -> Result<()> {
        if let Some(scope_path) = impl_.impl_scope_path() {
            self.impls_by_scope
                .insert(scope_path.clone(), impl_.clone().into());
        }
        for item in impl_.items_info() {
            let key = (TypeKey::of(impl_.self_type()), item.ident().to_string());
            self.impls.entry(key).or_default().push(impl_.clone());
        }
        Ok(())
    }

    pub fn add_trait_impl(&mut self, trait_impl: TraitImpl) -> Result<()> {
        if let Some(scope_path) = trait_impl.impl_scope_path() {
            self.impls_by_scope
                .insert(scope_path.clone(), trait_impl.clone().into());
        }
        // TODO: check impl conflicts
        self.trait_impls
            .entry(TypeKey::of(trait_impl.self_type()))
            .or_default()
            .push(trait_impl);
        Ok(())
    }

    pub fn add_failed_impl(&mut self, impl_: Arc<syn::ItemImpl>, error: Error) {
        let error = SerdeRc(Arc::new(error));
        let impl_ = SerdeRc(impl_);
        for item in &impl_.items {
            let ident = match item {
                syn::ImplItem::Fn(item) => item.sig.ident.clone(),
                syn::ImplItem::Const(item) => item.ident.clone(),
                syn::ImplItem::Type(item) => item.ident.clone(),
                syn::ImplItem::Macro(_) | syn::ImplItem::Verbatim(_) | _ => {
                    continue;
                }
            };
            self.failed_impls_by_item_name
                .entry(ident)
                .or_default()
                .push((impl_.clone(), error.clone()));
        }
    }

    pub fn failed_impls_by_item_name(&self, name: &Ident) -> &[FailedImpl] {
        self.failed_impls_by_item_name
            .get(name)
            .map(|v| &**v)
            .unwrap_or_default()
    }
}
