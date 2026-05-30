use {
    crate::{scope::ScopePath, type_::Type},
    std::rc::Rc,
};

#[derive(Debug, Clone)]
pub struct TraitDefinition {
    #[expect(dead_code)]
    pub parent_scope_path: ScopePath,
    pub syn_item: Rc<syn::ItemTrait>,
}

#[derive(Debug, Clone)]
pub struct TraitImpl {
    /// Type that implements the trait.
    pub type_: Type,
    pub trait_: TraitDefinition,
}
