use {
    crate::{
        Error, ErrorId, ErrorLevel, Result, ScopePath,
        definitions::{Knowns, Parameter, Parameters},
        packages::Definitions,
        path_resolver::PathContext,
        type_::{LifetimeParameter, Type, syn_type_to_type},
    },
    serde::{Deserialize, Serialize},
    std::{
        fmt::Display,
        hash::{Hash, Hasher},
        sync::Arc,
    },
    syn::Ident,
};

#[derive(derive_more::Debug, Serialize, Deserialize)]
struct TypeAliasItemInner {
    type_alias_scope_path: ScopePath,
    params: Vec<Parameter>,
    lifetime_params: Vec<LifetimeParameter>,
    #[serde(with = "serde_rc")]
    #[debug(skip)]
    item: Arc<syn::ItemType>,
}

/// Type namespace item corresponding to a type alias (`type Result = ...`).
///
/// `TypeAliasItem` is created and registered during scope initialization phase.
/// It can be used later at execution stage to obtain a `TypeAliasDefinition`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TypeAliasItem(#[serde(with = "serde_rc")] Arc<TypeAliasItemInner>);

impl PartialEq for TypeAliasItem {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}
impl Eq for TypeAliasItem {}
impl Hash for TypeAliasItem {
    fn hash<H: Hasher>(&self, state: &mut H) {
        Arc::as_ptr(&self.0).hash(state);
    }
}

impl TypeAliasItem {
    pub fn new(
        type_alias_scope_path: ScopePath,
        params: Vec<Parameter>,
        lifetime_params: Vec<LifetimeParameter>,
        item: Arc<syn::ItemType>,
    ) -> Self {
        Self(Arc::new(TypeAliasItemInner {
            type_alias_scope_path,
            params,
            lifetime_params,
            item,
        }))
    }

    pub fn ident(&self) -> &Ident {
        &self.0.item.ident
    }

    #[allow(dead_code)]
    pub fn type_alias_scope_path(&self) -> &ScopePath {
        &self.0.type_alias_scope_path
    }

    pub fn syn_generics(&self) -> &syn::Generics {
        &self.0.item.generics
    }

    pub fn params(&self) -> &[Parameter] {
        &self.0.params
    }

    /// The lifetime parameters the alias declares, in order.
    pub fn lifetime_params(&self) -> &[LifetimeParameter] {
        &self.0.lifetime_params
    }

    pub fn definition(
        &self,
        context: Definitions<'_>,
        error_level: ErrorLevel,
    ) -> Result<TypeAliasDefinition> {
        let path = &self.0.type_alias_scope_path;
        context
            .package_caches(path.package_id())?
            .type_aliases
            .get_or_compute(
                path,
                || {
                    Error::new(
                        ErrorId::CyclicDefinition,
                        &self.0.item.ident,
                        format!("cannot resolve type alias `{path}` because it depends on itself"),
                        "cyclic definition",
                        error_level,
                    )
                },
                || {
                    TypeAliasDefinition::parse(
                        context,
                        path,
                        &self.0.item,
                        self.0.params.clone(),
                        error_level,
                    )
                },
            )
    }

    pub fn description_for_error(&self) -> String {
        format!("type alias `{}`", self.0.item.ident)
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct TypeAliasDefinitionInner {
    type_alias_scope_path: ScopePath,
    ident: Ident,
    params: Parameters,
    type_: Type,
}

const _: () = const {
    const fn assert_send<T: Send>() {}

    assert_send::<TypeAliasDefinition>();
};

/// Type alias with resolved types.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TypeAliasDefinition(#[serde(with = "serde_rc")] Arc<TypeAliasDefinitionInner>);

impl Display for TypeAliasDefinition {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "type {}", self.0.ident)
    }
}

impl PartialEq for TypeAliasDefinition {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}
impl Eq for TypeAliasDefinition {}
impl Hash for TypeAliasDefinition {
    fn hash<H: Hasher>(&self, state: &mut H) {
        Arc::as_ptr(&self.0).hash(state);
    }
}

impl TypeAliasDefinition {
    pub fn parse(
        context: Definitions<'_>,
        type_alias_scope_path: &ScopePath,
        item: &syn::ItemType,
        params: Vec<Parameter>,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        // Type aliases don't inherit knowns from outer items.
        let bounds = context.scope_bounds(type_alias_scope_path, &Knowns::EMPTY, error_level)?;
        let type_ = syn_type_to_type(
            context,
            type_alias_scope_path,
            &item.ty,
            PathContext::Regular,
            &bounds.clone().into_knowns(),
            None,
            error_level,
        )?;
        Ok(Self(Arc::new(TypeAliasDefinitionInner {
            type_alias_scope_path: type_alias_scope_path.clone(),
            ident: item.ident.clone(),
            params: Parameters::new(params, bounds),
            type_,
        })))
    }

    #[allow(dead_code)]
    pub fn ident(&self) -> &Ident {
        &self.0.ident
    }

    #[allow(dead_code)]
    pub fn params(&self) -> &Parameters {
        &self.0.params
    }

    pub fn type_(&self) -> &Type {
        &self.0.type_
    }

    #[allow(dead_code)]
    pub fn type_alias_scope_path(&self) -> &ScopePath {
        &self.0.type_alias_scope_path
    }

    #[allow(dead_code)]
    pub fn description_for_error(&self) -> String {
        format!("type alias `{}`", self.ident())
    }
}
