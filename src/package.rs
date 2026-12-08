use {
    crate::{
        Error, FastIndexMap, bail,
        cache::CycleProtectedCache,
        context::Digest,
        definitions::{
            Bounds, ConstDefinition, EnumDefinition, FunctionDefinition, ImplRef, InherentImpl,
            Parameters, ResolvedInherentImpl, ResolvedTraitImpl, StaticDefinition,
            StructDefinition, TraitAliasDefinition, TraitDefinition, TraitImpl,
            TypeAliasDefinition, UnionDefinition,
        },
        error::{ErrorLevel, Result},
        execution,
        package_config::{PackageConfig, PackageDependencyConfig},
        package_id::PackageId,
        scope::{Scope, ScopeKind},
        scope_path::ScopePath,
        scoped,
        type_::{ClosureType, FnType, TypeKey},
        type_check::{ClosureKind, ConstBody, FunctionBody, ResolvedClosure},
    },
    indexmap::{IndexMap, IndexSet},
    parking_lot::Mutex,
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
    serde_rc::SerdeRc,
    std::{
        collections::{BTreeMap, btree_map},
        mem,
        sync::Arc,
    },
    syn::Ident,
    tracing::error,
};

pub type FailedImpl = (SerdeRc<Arc<syn::ItemImpl>>, SerdeRc<Arc<Error>>);

/// Anonymous const bodies, by the scope they were written in and the expression itself.
type ConstArgBodies =
    FastIndexMap<(ScopePath, SerdeRc<Arc<syn::Expr>>), SerdeRc<Arc<scoped::Expr>>>;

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
    /// `impl` blocks scope initialization found, waiting for impl registration.
    ///
    /// Collected here rather than returned, because an `impl` can sit anywhere a body can --
    /// a fn, a closure, a match arm, a const initializer -- and threading a return value
    /// out of every `scoped::build` function would mean touching all of them.
    ///
    /// Not serialized: registration drains this before the package is cached, and the
    /// registered impls keep the `AssociatedItems` it holds.
    #[serde(skip)]
    pending_impl_blocks: Vec<scoped::ImplBlock>,
    /// Bodies of the anonymous consts in this package: an array length or a const generic
    /// argument, built by scope initialization.
    ///
    /// An expression in type position is a const like any other, and like any const body it
    /// may open a scope and declare items -- Rust allows a whole `impl` block in one. A scope
    /// can only be created while scope initialization holds `&mut`, and an unnamed scope's id
    /// is its position among its parent's children, so a scope minted later would be a
    /// different one on every repeat of the same type parse. The body is therefore built here
    /// and parked for the stage that evaluates it.
    ///
    /// Keyed by structure rather than by position: `syn`'s `Hash`/`Eq` ignore spans, so the
    /// same expression written twice in one scope is one entry while two expansions of one
    /// macro stay distinct. A span key was never available anyway -- `Span` is not `Hash`.
    const_arg_bodies: ConstArgBodies,
    /// Definitions resolved so far for this package's items.
    ///
    /// Not serialized: the package cache stores the result of the eager stages only, and a
    /// definition is a lazy-stage result. It is also not always serializable -- native
    /// implementations are function pointers installed over `core`'s definitions at startup.
    #[serde(skip)]
    caches: PackageCaches,
}

/// Memoized definitions for one package's items, keyed by the item's scope path.
///
/// Consts and statics are keyed by their parent scope and name instead, because they
/// introduce no scope of their own.
#[derive(Debug, Default)]
pub struct PackageCaches {
    pub structs: CycleProtectedCache<ScopePath, StructDefinition>,
    pub enums: CycleProtectedCache<ScopePath, EnumDefinition>,
    pub unions: CycleProtectedCache<ScopePath, UnionDefinition>,
    pub functions: CycleProtectedCache<ScopePath, FunctionDefinition>,
    pub type_aliases: CycleProtectedCache<ScopePath, TypeAliasDefinition>,
    pub trait_aliases: CycleProtectedCache<ScopePath, TraitAliasDefinition>,
    pub consts: CycleProtectedCache<(ScopePath, Ident), ConstDefinition>,
    pub statics: CycleProtectedCache<(ScopePath, Ident), StaticDefinition>,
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
    /// The memory of each static, initialized on first use and never dropped: anything may
    /// hold a pointer into it, and a `static mut` is written in place. See
    /// [`StaticDefinition::value`].
    pub static_values: CycleProtectedCache<(ScopePath, Ident), Arc<execution::OwnedMemoryBuffer>>,
    /// Bounds declared by each scope's owner, computed on first request.
    pub bounds: CycleProtectedCache<ScopePath, Bounds>,
    /// The generic parameters each struct, enum, union, type alias and trait declares, as
    /// its definition has them: see [`Parameters::declared`].
    pub parameters: CycleProtectedCache<ScopePath, Parameters>,
    /// Bounds declared on the associated types of each trait: see
    /// [`TraitItem::item_bounds`](crate::definitions::TraitItem::item_bounds).
    pub trait_item_bounds: CycleProtectedCache<ScopePath, Bounds>,

    pub resolved_closures: Mutex<IndexMap<ClosureType, ResolvedClosure>>,
    /// The `Fn`/`FnMut`/`FnOnce` methods generated for function pointers, one per signature
    /// and trait. Created on first use, with the body of each in `function_bodies`.
    pub fn_pointer_redirects: Mutex<IndexMap<(FnType, ClosureKind), FunctionDefinition>>,
}

impl Package {
    pub fn new(config: PackageConfig, input_digest: Option<Digest>) -> Result<Self> {
        let root_path = ScopePath::new_package_root(config.package_id.clone());
        let root_scope = Scope::new(None, root_path.clone(), ScopeKind::PackageRoot);
        let mut extern_prelude = IndexMap::new();

        for (name, dependency) in &config.dependencies {
            if !dependency.in_extern_prelude {
                continue;
            }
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
            pending_impl_blocks: Vec::new(),
            const_arg_bodies: ConstArgBodies::default(),
            caches: PackageCaches::default(),
        })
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

    pub fn add_pending_impl_block(&mut self, impl_block: scoped::ImplBlock) {
        self.pending_impl_blocks.push(impl_block);
    }

    pub fn take_pending_impl_blocks(&mut self) -> Vec<scoped::ImplBlock> {
        mem::take(&mut self.pending_impl_blocks)
    }

    pub fn add_const_arg_body(
        &mut self,
        scope_path: ScopePath,
        expr: Arc<syn::Expr>,
        body: Arc<scoped::Expr>,
    ) {
        self.const_arg_bodies
            .insert((scope_path, SerdeRc(expr)), SerdeRc(body));
    }

    pub fn const_arg_body(
        &self,
        scope_path: &ScopePath,
        expr: &Arc<syn::Expr>,
    ) -> Option<&Arc<scoped::Expr>> {
        // Cloning to build the key: `syn::Expr` is hashed by structure, so there is no
        // borrowed form of it to look up by.
        self.const_arg_bodies
            .get(&(scope_path.clone(), SerdeRc(Arc::clone(expr))))
            .map(|body| &body.0)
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

        if !dependency.in_extern_prelude {
            return Ok(());
        }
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
