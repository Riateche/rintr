use {
    crate::value::ValueBox,
    std::{
        collections::HashMap,
        fmt::{Debug, Formatter},
    },
    tracing::warn,
};

#[derive(Debug)]
pub enum FieldsValueKind {
    Named(HashMap<String, ValueBox>),
    Unnamed(Vec<ValueBox>),
    Unit,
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
