use {
    crate::{method::Method, scope_path::ScopePath, type_::Type},
    derive_more::PartialEq,
    parking_lot::Mutex,
    std::sync::Arc,
    syn::Ident,
};

#[derive(Debug, Clone)]
pub struct TraitItem {
    pub scope_path: ScopePath,
    pub item: syn::ItemTrait,
    pub definition: Arc<Mutex<Option<TraitDefinition>>>,
}

impl PartialEq for TraitItem {
    fn eq(&self, other: &Self) -> bool {
        self.scope_path == other.scope_path
            && self.item == other.item
            && Arc::ptr_eq(&self.definition, &other.definition)
    }
}

impl TraitItem {
    pub fn new(scope_path: ScopePath, item: syn::ItemTrait) -> Self {
        Self {
            scope_path,
            item,
            definition: Arc::new(Mutex::new(None)),
        }
    }
}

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
