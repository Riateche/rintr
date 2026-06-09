use {crate::scope::ScopePath, std::fmt::Display, syn::Ident};

// TODO: cheap clone
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct EnumDefinition {
    pub parent_scope_path: ScopePath,
    pub ident: Ident,
    pub variants: Vec<String>,
}

impl Display for EnumDefinition {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "enum {}", self.ident)
    }
}
