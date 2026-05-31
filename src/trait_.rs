use {
    crate::{method::Method, scope::ScopePath, type_::Type},
    std::rc::Rc,
    syn::Ident,
};

#[derive(Debug, Clone)]
pub struct TraitPath {
    #[expect(dead_code)]
    pub parent_scope_path: ScopePath,
    #[expect(dead_code)]
    pub ident: Ident,
}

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
    #[expect(dead_code)]
    pub trait_: TraitDefinition,
    pub methods: Vec<Method>,
}
