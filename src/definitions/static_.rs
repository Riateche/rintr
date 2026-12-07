//! `static` items.

use {
    crate::{
        ScopePath,
        definitions::{Elision, Knowns},
        error::{Error, ErrorId, ErrorLevel, Result},
        execution,
        packages::Definitions,
        path_resolver::PathContext,
        scoped,
        type_::{Type, TypeParseContext, syn_type_to_type},
        type_check::{ConstAnalysisInput, ConstBody},
    },
    serde::{Deserialize, Serialize},
    std::sync::Arc,
    syn::Ident,
};

#[derive(derive_more::Debug, Serialize, Deserialize)]
struct StaticItemInner {
    parent_scope_path: ScopePath,
    #[serde(with = "serde_rc")]
    #[debug(skip)]
    item: Arc<syn::ItemStatic>,
    /// The initializer, as built by scope initialization.
    #[serde(with = "serde_rc")]
    body: Arc<scoped::Expr>,
}

/// Type namespace item corresponding to a `static`.
///
/// `StaticItem` is created and registered during scope initialization phase.
/// It can be used later at execution stage to obtain a `StaticDefinition`.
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

    pub fn item(&self) -> &syn::ItemStatic {
        &self.0.item
    }

    pub fn definition(
        &self,
        context: Definitions<'_>,
        error_level: ErrorLevel,
    ) -> Result<StaticDefinition> {
        let parent = &self.0.parent_scope_path;
        let ident = &self.0.item.ident;
        context
            .package_caches(parent.package_id())?
            .statics
            .get_or_compute(
                &(parent.clone(), ident.clone()),
                || {
                    Error::new(
                        ErrorId::CyclicDefinition,
                        ident,
                        format!(
                            "cannot resolve static `{parent}::{ident}` because it depends on itself"
                        ),
                        "cyclic definition",
                        error_level,
                    )
                },
                || StaticDefinition::parse(context, self, error_level),
            )
    }
}

#[derive(derive_more::Debug, Serialize, Deserialize)]
struct StaticDefinitionInner {
    parent_scope_path: ScopePath,
    ident: Ident,
    type_: Type,
    is_mutable: bool,
    body: ConstAnalysisInput,
}

/// `static` item with resolved types.
///
/// Unlike a const, a static is a place rather than a value: every use refers to the same
/// memory, which [`Self::value`] allocates and initializes on first use. A `static mut`
/// is written through that memory too.
///
/// A static cannot be generic and cannot appear in an impl or a trait, so there is nothing
/// to substitute into it.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StaticDefinition(#[serde(with = "serde_rc")] Arc<StaticDefinitionInner>);

impl PartialEq for StaticDefinition {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl StaticDefinition {
    fn parse(context: Definitions<'_>, item: &StaticItem, error_level: ErrorLevel) -> Result<Self> {
        let parent_scope_path = &item.0.parent_scope_path;
        let syn_item = &item.0.item;
        // A lifetime that the type leaves out is `'static`.
        let mut elision = Elision::for_static();
        let type_ = syn_type_to_type(
            context,
            parent_scope_path,
            &syn_item.ty,
            PathContext::Regular,
            // A `static` has no generics and lives in module scope.
            &Knowns::EMPTY,
            &mut TypeParseContext::with_elision(&mut elision),
            error_level,
        )?;
        Ok(Self(Arc::new(StaticDefinitionInner {
            parent_scope_path: parent_scope_path.clone(),
            ident: syn_item.ident.clone(),
            is_mutable: matches!(syn_item.mutability, syn::StaticMutability::Mut(_)),
            type_: type_.clone(),
            body: ConstAnalysisInput::new(
                syn_item.clone().into(),
                item.0.body.clone(),
                None,
                Knowns::empty(),
                type_,
                parent_scope_path.clone(),
            ),
        })))
    }

    pub fn ident(&self) -> &Ident {
        &self.0.ident
    }

    pub fn type_(&self) -> &Type {
        &self.0.type_
    }

    pub fn is_mutable(&self) -> bool {
        self.0.is_mutable
    }

    /// The memory holding this static, evaluating the initializer the first time it is
    /// asked for.
    ///
    /// Every use of the static, from anywhere, gets this same buffer, so writes through it
    /// are seen by all later reads. That is why it lives in
    /// [`PackageCaches`](crate::package::PackageCaches) rather than next to
    /// [`Instantiations::const_values`](crate::instantiations::Instantiations::const_values):
    /// the instantiations are dropped whenever the set of loaded packages changes and keyed
    /// by error level, and either would hand out a second, freshly initialized copy.
    ///
    /// The initializer is lowered here and nowhere else, since it only ever runs once.
    pub fn value(
        &self,
        context: Definitions<'_>,
        evaluate: impl FnOnce(&execution::Body) -> Result<execution::OwnedMemoryBuffer>,
        error_level: ErrorLevel,
    ) -> Result<Arc<execution::OwnedMemoryBuffer>> {
        let parent = &self.0.parent_scope_path;
        let ident = &self.0.ident;
        context
            .package_caches(parent.package_id())?
            .static_values
            .get_or_compute(
                &(parent.clone(), ident.clone()),
                || {
                    Error::new(
                        ErrorId::CyclicDefinition,
                        ident,
                        format!(
                            "cannot evaluate static `{parent}::{ident}` \
                             because its initializer reads it"
                        ),
                        "cyclic definition",
                        error_level,
                    )
                },
                || {
                    let body = ConstBody::parse(context, &self.0.body)?.lower(context)?;
                    evaluate(&body).map(Arc::new)
                },
            )
    }
}
