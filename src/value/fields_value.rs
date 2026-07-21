use {
    crate::value::ValueBox,
    std::{
        collections::HashMap,
        fmt::{Debug, Formatter},
    },
    syn::Ident,
    tracing::warn,
};

#[derive(Debug)]
pub enum FieldsValueKind {
    Named(HashMap<Ident, ValueBox>),
    Unnamed(Vec<ValueBox>),
    Unit,
}

impl FieldsValueKind {
    pub fn as_named(&self) -> Option<&HashMap<Ident, ValueBox>> {
        if let Self::Named(v) = self {
            Some(v)
        } else {
            None
        }
    }

    pub fn as_unnamed(&self) -> Option<&Vec<ValueBox>> {
        if let Self::Unnamed(v) = self {
            Some(v)
        } else {
            None
        }
    }

    pub fn count(&self) -> usize {
        match self {
            FieldsValueKind::Named(items) => items.len(),
            FieldsValueKind::Unnamed(items) => items.len(),
            FieldsValueKind::Unit => 0,
        }
    }
}

pub struct DebugFieldFormatter<'a>(pub &'a ValueBox);

impl Debug for DebugFieldFormatter<'_> {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        match self.0.display() {
            Ok(text) => write!(f, "{}", text),
            Err(error) => {
                warn!(?error, "display error");
                write!(f, "<error>")
            }
        }
    }
}
