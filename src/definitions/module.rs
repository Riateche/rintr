#[derive(Debug, Clone)]
pub struct ModuleDefinition {
    #[expect(dead_code, reason = "will use later")]
    pub syn_item: syn::ItemMod,
}
