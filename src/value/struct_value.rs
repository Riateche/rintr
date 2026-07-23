use {
    crate::{
        definitions::{FieldsDefinitionKind, StructDefinition},
        type_::{StructType, Type},
        value::{FieldsValueKind, Value, fields_value::DebugFieldFormatter},
    },
    proc_macro2::Span,
    std::fmt::{Debug, Display, Formatter},
    tracing::warn,
};

#[derive(Debug)]
pub struct StructValue {
    type_: StructDefinition,
    generics: Vec<Type>,
    fields: FieldsValueKind,
}

impl StructValue {
    // `fields` must be pre-validated.
    pub fn new_validated(
        type_: StructDefinition,
        generics: Vec<Type>,
        fields: FieldsValueKind,
    ) -> Self {
        Self {
            type_,
            generics,
            fields,
        }
    }

    pub fn fields(&self) -> &FieldsValueKind {
        &self.fields
    }
}

impl Value for StructValue {
    fn type_(&self) -> Type {
        Type::Struct(StructType::new(
            self.type_.type_scope().clone(),
            self.generics.clone(),
        ))
    }

    fn to_bytes(&self, span: &Span) -> anyhow::Result<Vec<u8>> {
        let mut buf = Vec::new();
        self.fields.to_bytes(self.type_.fields(), span, &mut buf)?;
        Ok(buf)
    }

    fn display(&self) -> String {
        format!("{}", DisplayFormatter(self))
    }
}

struct DisplayFormatter<'a>(&'a StructValue);

impl Display for DisplayFormatter<'_> {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        match &self.0.fields {
            FieldsValueKind::Named(fields) => {
                let FieldsDefinitionKind::Named {
                    by_declaration_order,
                    ..
                } = self.0.type_.fields()
                else {
                    warn!(value = ?self.0, "fields kind mismatch");
                    return write!(f, "<error>");
                };
                let mut debug_struct = f.debug_struct(&self.0.type_.ident().to_string());
                for field_declaration in by_declaration_order {
                    let Some(ident) = field_declaration.ident() else {
                        warn!(value = ?self.0, "missing field name in named fields");
                        return write!(f, "<error>");
                    };
                    let Some(value) = fields.get(ident) else {
                        warn!(value = ?self.0, "missing field");
                        return write!(f, "<error>");
                    };
                    debug_struct.field(&ident.to_string(), &DebugFieldFormatter(value));
                }

                debug_struct.finish()
            }
            FieldsValueKind::Unnamed(fields) => {
                let mut f = f.debug_tuple(&self.0.type_.ident().to_string());
                for value in fields {
                    f.field(&DebugFieldFormatter(value));
                }
                f.finish()
            }
            FieldsValueKind::Unit => {
                write!(f, "{}", self.0.type_.ident())
            }
        }
    }
}
