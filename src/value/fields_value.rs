use {
    crate::{
        bail1,
        context::InterpreterContext,
        definitions::FieldsDefinitionKind,
        error::{Context1, ErrorLevel, Result},
        value::ValueBox,
    },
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
        context: &InterpreterContext,
        span: &Span,
        out: &mut Vec<u8>,
    ) -> Result<()> {
        match self {
            FieldsValueKind::Named(items) => {
                let FieldsDefinitionKind::Named(fields) = definition else {
                    bail1!(ErrorLevel::Detailed, "field definition/value kind mismatch");
                };
                for field in fields.values() {
                    let ident = field
                        .ident()
                        .context1(ErrorLevel::Detailed, "missing ident in named field")?;
                    let item = items
                        .get(ident)
                        .context1(ErrorLevel::Detailed, "missing field in FieldsValueKind")?;
                    let bytes = item.with(span, |item| item.to_bytes(context, span))??;
                    out.extend(bytes);
                }
            }
            FieldsValueKind::Unnamed(items) => {
                for item in items {
                    let bytes = item.with(span, |item| item.to_bytes(context, span))??;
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
