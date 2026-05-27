use syn::Ident;

#[derive(Debug, Clone)]
pub struct EnumDefinition {
    pub ident: Ident,
    pub syn_item: syn::ItemEnum,
    pub variants: Vec<String>,
}
