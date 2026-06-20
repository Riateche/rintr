use crate::scope_path::ScopePath;

#[derive(Debug, Clone)]
pub struct ModuleDefinition {
    pub scope_path: ScopePath,
    #[expect(dead_code, reason = "will use later")]
    pub syn_item: Option<syn::ItemMod>,
}
