use {
    crate::{method::Method, scope::ScopePath, type_::Type},
    std::rc::Rc,
    syn::Ident,
};

#[derive(Debug, Clone)]
pub struct TraitPath {
    pub parent_scope_path: ScopePath,
    pub ident: Ident,
}

#[derive(Debug, Clone)]
pub struct TraitDefinition {
    pub parent_scope_path: ScopePath,
    pub syn_item: Rc<syn::ItemTrait>,
}

#[derive(Debug, Clone)]
pub struct TraitImpl {
    /// Type that implements the trait.
    pub type_: Type,
    pub trait_: TraitDefinition,
    pub methods: Vec<Method>,
}
