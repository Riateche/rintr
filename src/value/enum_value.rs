use {
    crate::{
        definitions::{EnumVariantDefinition, FieldsDefinitionKind},
        error::unsupported,
        type_::{EnumType, Type},
        value::{FieldsValueKind, Value, fields_value::DebugFieldFormatter},
    },
    anyhow::bail,
    proc_macro2::Span,
    std::fmt::{Debug, Display, Formatter},
    tracing::warn,
};

#[derive(Debug)]
pub struct EnumValue {
    variant_definition: EnumVariantDefinition,
    enum_generics: Vec<Type>,
    fields: FieldsValueKind,
}

impl EnumValue {
    pub fn new_validated(
        variant_definition: EnumVariantDefinition,
        enum_generics: Vec<Type>,
        fields: FieldsValueKind,
    ) -> Self {
        Self {
            variant_definition,
            enum_generics,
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
        Type::Enum(EnumType::new(
            self.variant_definition.enum_scope_path().clone(),
            self.enum_generics.clone(),
        ))
    }

    fn to_bytes(&self, span: &Span) -> anyhow::Result<Vec<u8>> {
        bail!(unsupported(span, "enum byte representation"));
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
                let FieldsDefinitionKind::Named {
                    by_declaration_order,
                    ..
                } = self.0.variant_definition.fields()
                else {
                    warn!(value = ?self.0, "fields kind mismatch");
                    return write!(f, "<error>");
                };
                let mut debug_struct =
                    f.debug_struct(&self.0.variant_definition.ident().to_string());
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
