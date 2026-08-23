use {
    crate::{
        ErrorLevel, Result, ScopePath,
        context::InterpreterContext,
        definitions::{Bounds, TypeParameter, TypeParameters},
        path_resolver::PathContext,
        type_::Type,
        type_inference::syn_type_to_type,
    },
    parking_lot::Mutex,
    serde::{Deserialize, Serialize},
    std::{
        fmt::Display,
        hash::{Hash, Hasher},
        sync::Arc,
    },
    syn::Ident,
};

#[derive(Debug, Serialize, Deserialize)]
struct TypeAliasItemInner {
    type_alias_scope_path: ScopePath,
    type_params: Vec<TypeParameter>,
    #[serde(with = "serde_rc")]
    item: Arc<syn::ItemType>,
    #[serde(with = "serde_rc")]
    definition: Arc<Mutex<Option<TypeAliasDefinition>>>,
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
        type_params: Vec<TypeParameter>,
        item: Arc<syn::ItemType>,
    ) -> Self {
        Self(Arc::new(TypeAliasItemInner {
            type_alias_scope_path,
            type_params,
            item,
            definition: Default::default(),
        }))
    }

    pub fn ident(&self) -> &Ident {
        &self.0.item.ident
    }

    pub fn type_alias_scope_path(&self) -> &ScopePath {
        &self.0.type_alias_scope_path
    }

    pub fn type_params(&self) -> &[TypeParameter] {
        &self.0.type_params
    }

    pub fn definition(
        &self,
        context: &InterpreterContext,
        error_level: ErrorLevel,
    ) -> Result<TypeAliasDefinition> {
        let mut lock = self.0.definition.lock();
        if let Some(value) = &*lock {
            return Ok(value.clone());
        }
        let definition = TypeAliasDefinition::parse(
            context,
            &self.0.type_alias_scope_path,
            &self.0.item,
            self.0.type_params.clone(),
            error_level,
        )?;
        *lock = Some(definition.clone());
        Ok(definition)
    }

    pub fn description_for_error(&self) -> String {
        format!("type alias `{}`", self.0.item.ident)
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct TypeAliasDefinitionInner {
    type_alias_scope_path: ScopePath,
    ident: Ident,
    type_params: TypeParameters,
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
        context: &InterpreterContext,
        type_alias_scope_path: &ScopePath,
        item: &syn::ItemType,
        type_parameters: Vec<TypeParameter>,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        let bounds = Bounds::parse(context, type_alias_scope_path, &item.generics, error_level)?;
        context
            .scopes
            .get(type_alias_scope_path)?
            .set_bounds(bounds.clone());
        let type_ = syn_type_to_type(
            context,
            type_alias_scope_path,
            &item.ty,
            PathContext::Regular,
            error_level,
        )?;
        Ok(Self(Arc::new(TypeAliasDefinitionInner {
            type_alias_scope_path: type_alias_scope_path.clone(),
            ident: item.ident.clone(),
            type_params: TypeParameters::new(type_parameters, bounds),
            type_,
        })))
    }

    #[allow(dead_code)]
    pub fn ident(&self) -> &Ident {
        &self.0.ident
    }

    #[allow(dead_code)]
    pub fn type_params(&self) -> &TypeParameters {
        &self.0.type_params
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
