use {
    crate::{method::Method, scope_path::ScopePath, type_::Type},
    derive_more::PartialEq,
    std::sync::Arc,
    syn::Ident,
};

#[derive(Debug, Clone)]
pub struct TraitPath {
    pub parent_scope_path: ScopePath,
    pub ident: Ident,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TraitDefinition {
    pub parent_scope_path: ScopePath,
    pub syn_item: Arc<syn::ItemTrait>,
}

#[derive(Debug, Clone)]
pub struct TraitImpl {
    /// Type that implements the trait.
    pub type_: Type,
    pub trait_: TraitDefinition,
    pub methods: Vec<Method>,
}
