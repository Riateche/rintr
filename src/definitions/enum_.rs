use {
    crate::{
        scope::ScopePath,
        struct_::{Ident2, Span2},
    },
    std::fmt::Display,
};

// TODO: cheap clone
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct EnumDefinition {
    pub parent_scope_path: ScopePath,
    pub ident: Ident2,
    pub variants: Vec<String>,
    pub span: Span2,
}

impl Display for EnumDefinition {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "enum {}", self.ident)
    }
}
