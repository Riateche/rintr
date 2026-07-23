use {
    crate::{definitions::FieldsDefinitionKind, value::ValueBox},
    anyhow::{Context, bail},
    proc_macro2::Span,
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

    pub fn to_bytes(
        &self,
        definition: &FieldsDefinitionKind,
        span: &Span,
        out: &mut Vec<u8>,
    ) -> anyhow::Result<()> {
        match self {
            FieldsValueKind::Named(items) => {
                let FieldsDefinitionKind::Named {
                    by_declaration_order,
                    ..
                } = definition
                else {
                    bail!("field definition/value kind mismatch");
                };
                for field in by_declaration_order {
                    let ident = field.ident().context("missing ident in named field")?;
                    let item = items
                        .get(ident)
                        .context("missing field in FieldsValueKind")?;
                    let bytes = item.with(span, |item| item.to_bytes(span))??;
                    out.extend(bytes);
                }
            }
            FieldsValueKind::Unnamed(items) => {
                for item in items {
                    let bytes = item.with(span, |item| item.to_bytes(span))??;
                    out.extend(bytes);
                }
            }
            FieldsValueKind::Unit => {}
        }
        Ok(())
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
