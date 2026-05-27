use syn::Ident;

#[derive(Debug, Clone)]
pub struct EnumDefinition {
    pub ident: Ident,
    #[expect(dead_code, reason = "will use later")]
    pub syn_item: syn::ItemEnum,
    pub variants: Vec<String>,
}
