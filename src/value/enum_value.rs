use {
    crate::{
        context::InterpreterContext,
        definitions::{EnumVariantDefinition, FieldsDefinitionKind},
        ensure1,
        error::{Context1, Error, ErrorLevel, Result},
        type_::Type,
        value::{FieldsValueKind, Value, fields_value::DebugFieldFormatter},
    },
    proc_macro2::Span,
    std::fmt::{Debug, Display, Formatter},
    tracing::warn,
};

#[derive(Debug)]
pub struct EnumValue {
    variant_definition: EnumVariantDefinition,
    fields: FieldsValueKind,
}

impl EnumValue {
    pub fn new_validated(
        variant_definition: EnumVariantDefinition,
        fields: FieldsValueKind,
    ) -> Self {
        Self {
            variant_definition,
            fields,
        }
    }

    pub fn variant_definition(&self) -> &EnumVariantDefinition {
        &self.variant_definition
    }

    pub fn fields(&self) -> &FieldsValueKind {
        &self.fields
    }
}

impl Value for EnumValue {
    fn type_(&self) -> Type {
        Type::Enum(self.variant_definition.as_type())
    }

    fn to_bytes(&self, context: &InterpreterContext, span: &Span) -> Result<Vec<u8>> {
        let definition = self.variant_definition.enum_();
        let total_size = definition
            .byte_size(context, span)
            .map_err(Error::from_anyhow_shim)?
            .context1(ErrorLevel::Detailed, "unsized type")?;
        let mut buf = Vec::with_capacity(total_size);
        if definition.has_discriminant_bytes() {
            buf.extend(self.variant_definition.discriminant().to_bytes());
        }
        self.fields
            .to_bytes(self.variant_definition.fields(), context, span, &mut buf)?;
        ensure1!(
            buf.len() <= total_size,
            ErrorLevel::Detailed,
            "enum repr too long"
        );
        buf.resize(total_size, 0);
        Ok(buf)
    }

    fn display(&self) -> String {
        format!("{}", DisplayFormatter(self))
    }
}

struct DisplayFormatter<'a>(&'a EnumValue);

impl Display for DisplayFormatter<'_> {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        match &self.0.fields {
            FieldsValueKind::Named(fields) => {
                let FieldsDefinitionKind::Named(declaration_fields) =
                    self.0.variant_definition.fields()
                else {
                    warn!(value = ?self.0, "fields kind mismatch");
                    return write!(f, "<error>");
                };
                let mut debug_struct =
                    f.debug_struct(&self.0.variant_definition.ident().to_string());
                for field_declaration in declaration_fields.values() {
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
                let mut f = f.debug_tuple(&self.0.variant_definition.ident().to_string());
                for value in fields {
                    f.field(&DebugFieldFormatter(value));
                }
                f.finish()
            }
            FieldsValueKind::Unit => {
                write!(f, "{}", self.0.variant_definition.ident())
            }
        }
    }
}
