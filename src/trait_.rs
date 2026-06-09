use {
    crate::{method::Method, scope::ScopePath, syntax::Ident2, type_::Type},
    std::sync::Arc,
};

#[derive(Debug, Clone)]
pub struct TraitPath {
    pub parent_scope_path: ScopePath,
    pub ident: Ident2,
}

#[derive(Debug, Clone)]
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
