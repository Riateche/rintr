use syn::Ident;

#[derive(Debug, Clone)]
pub struct ModuleDefinition {
    pub ident: Ident,
    pub syn_item: syn::ItemMod,
}
