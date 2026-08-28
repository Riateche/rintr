use {
    crate::{
        analysis::{context::AnalysisContext, member_text, pattern::Pattern},
        bail,
        context::InterpreterContext,
        definitions::{
            EnumVariantDiscriminantValue, FieldDefinition, FieldsDefinitionKind,
            StructOrVariantDefinition,
        },
        error::{Context, Error, ErrorId, ErrorLevel, Result},
        execution::{ExecutionContext, MemoryRef},
        type_::Type,
        value::{EnumValue, FieldsValueKind, StructValue, ValueBox},
    },
    cadd::convert::IntoType,
    derive_more::From,
    indexmap::IndexMap,
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
    std::{borrow::Cow, collections::HashSet},
    syn::{Ident, spanned::Spanned},
};

#[derive(Debug, Clone, From, Serialize, Deserialize)]
pub enum SynPatStructOrVariant {
    Ident(syn::PatIdent),
    Path(syn::PatPath),
    Struct(syn::PatStruct),
    Tuple(syn::PatTupleStruct),
}

impl SynPatStructOrVariant {
    pub fn span(&self) -> Cow<'_, Span> {
        match self {
            SynPatStructOrVariant::Ident(v) => v.span(),
            SynPatStructOrVariant::Path(v) => v.span(),
            SynPatStructOrVariant::Struct(v) => v.span(),
            SynPatStructOrVariant::Tuple(v) => v.span(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StructOrVariantPattern {
    pub definition: StructOrVariantDefinition,
    pub fields: PatternFields,
    pub syn_repr: SynPatStructOrVariant,
}

impl StructOrVariantPattern {
    pub fn resolve(&mut self, context: &mut AnalysisContext<'_>, self_type: &Type) -> Result<()> {
        self.definition = self.definition.substitute_params(
            context.interpreter,
            &self.syn_repr.span(),
            context.current_type_substitutions,
            context.error_level,
        )?;
        for field in self.fields.fields_mut() {
            field.resolve(context)?;
        }
        context.equalize_types(
            &self.definition.as_type(),
            &self.syn_repr.span(),
            self_type,
            None,
        )
    }

    pub fn match_value(
        &self,
        value: &ValueBox,
        context: &mut ExecutionContext<'_, '_>,
    ) -> Result<bool> {
        let span = self.syn_repr.span();
        // Collect the fields we need before matching: the sub-patterns run with the
        // value unlocked, and one of them may want to read it again.
        let fields = {
            let value_guard = value.try_read(&span)?;
            let fields = match &self.definition {
                StructOrVariantDefinition::Struct(_) => value_guard
                    .downcast_ref::<StructValue>()
                    .map(|value| value.fields()),
                StructOrVariantDefinition::Variant(definition) => {
                    let value = value_guard
                        .downcast_ref::<EnumValue>()
                        .context(context.error_level, "expected an enum value")?;
                    if value.variant_definition().ident() != definition.ident() {
                        return Ok(false);
                    }
                    Some(value.fields())
                }
            }
            .context(context.error_level, "value kind does not match the pattern")?;
            self.fields.collect_values(fields, context)?
        };

        for (pattern, field_value) in self.fields.fields().iter().zip(&fields) {
            if !pattern.pattern.match_value(field_value, context)? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    pub fn match_value2(
        &self,
        value: &MemoryRef,
        context: &mut ExecutionContext<'_, '_>,
    ) -> Result<bool> {
        let fields_value = match &self.definition {
            StructOrVariantDefinition::Struct(_) => value.clone(),
            StructOrVariantDefinition::Variant(definition) => {
                let byte_size = definition.discriminant().byte_size();
                let discriminant_value = EnumVariantDiscriminantValue::load_from_memory(
                    &value.slice(..byte_size)?,
                    definition.enum_().discriminant_type(),
                )?;
                if discriminant_value != definition.discriminant() {
                    return Ok(false);
                }
                value.slice(byte_size..)?
            }
        };
        let fields_definition = self.definition.fields();

        for field in self.fields.fields() {
            // TODO: refactor
            let member = if let Some(ident) = field.field_definition.ident().cloned() {
                syn::Member::Named(ident)
            } else {
                syn::Member::Unnamed(syn::Index {
                    index: field.field_definition.index() as u32,
                    span: field.syn_repr.span().into_owned(),
                })
            };
            let offset = fields_definition.field_offset(&member, context.interpreter)?;
            let size = field
                .field_definition
                .type_()
                .byte_size(context.interpreter, &field.syn_repr.span())?;
            let value_slice = fields_value.slice(offset..offset + size)?;
            if !field.pattern.match_value2(&value_slice, context)? {
                return Ok(false);
            }
        }

        Ok(true)
    }

    pub fn substitute_params(
        &self,
        context: &InterpreterContext,
        span: &Span,
        mapping: &IndexMap<Type, Type>,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        Ok(Self {
            definition: self
                .definition
                .substitute_params(context, span, mapping, error_level)?,
            fields: self
                .fields
                .substitute_params(context, span, mapping, error_level)?,
            syn_repr: self.syn_repr.clone(),
        })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PatternField {
    pub pattern: Box<Pattern>,
    pub field_definition: FieldDefinition,
    pub syn_repr: SynPatOrPatField,
}

impl PatternField {
    pub fn resolve(&mut self, context: &mut AnalysisContext<'_>) -> Result<()> {
        self.field_definition = self.field_definition.substitute_params(
            context.interpreter,
            &self.syn_repr.span(),
            context.current_type_substitutions,
            context.error_level,
        )?;
        self.pattern.resolve(context)?;
        context.equalize_types(
            &self.pattern.type_,
            &self.pattern.syn_repr.span(),
            self.field_definition.type_(),
            None,
        )
    }

    pub fn substitute_params(
        &self,
        context: &InterpreterContext,
        span: &Span,
        mapping: &IndexMap<Type, Type>,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        Ok(Self {
            pattern: Box::new(self.pattern.substitute_params(
                context,
                span,
                mapping,
                error_level,
            )?),
            field_definition: self.field_definition.substitute_params(
                context,
                span,
                mapping,
                error_level,
            )?,
            syn_repr: self.syn_repr.clone(),
        })
    }
}

#[derive(Debug, Clone, From, Serialize, Deserialize)]
pub enum SynPatOrPatField {
    Pat(syn::Pat),
    PatField(syn::FieldPat),
}

impl SynPatOrPatField {
    pub fn span(&self) -> Cow<'_, Span> {
        match self {
            SynPatOrPatField::Pat(pat) => pat.span(),
            SynPatOrPatField::PatField(pat) => pat.span(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum PatternFields {
    Named {
        // in syn_repr: rest
        fields: Vec<PatternField>,
        syn_repr: syn::PatStruct,
    },
    Unnamed {
        fields: Vec<PatternField>,
        syn_repr: SynPatTupleOrNamedStruct,
    },
    Unit,
}

#[derive(Debug, Clone, From, Serialize, Deserialize)]
pub enum SynPatTupleOrNamedStruct {
    Tuple(syn::PatTupleStruct),
    Named(syn::PatStruct),
}

impl PatternFields {
    pub fn from_tuple_struct_pattern(
        syn_repr: syn::PatTupleStruct,
        definition: &StructOrVariantDefinition,
        context: &mut AnalysisContext<'_>,
    ) -> Result<Self> {
        if let FieldsDefinitionKind::Unnamed(fields) = definition.fields() {
            if fields.len() != syn_repr.elems.len() {
                bail!(Error::new(
                    ErrorId::InvalidPattern,
                    &syn_repr.elems,
                    format!(
                        "this pattern has {} fields, but the corresponding tuple struct has {} fields",
                        syn_repr.elems.len(),
                        fields.len()
                    ),
                    "invalid number of fields",
                    context.error_level
                ));
            }
            let mut output_fields = Vec::new();
            for (syn_pattern, field_definition) in syn_repr.elems.iter().zip(fields) {
                let pattern = Pattern::new(syn_pattern.clone(), context)?;
                output_fields.push(PatternField {
                    pattern: Box::new(pattern),
                    field_definition: field_definition.clone(),
                    syn_repr: syn_pattern.clone().into(),
                });
            }
            Ok(PatternFields::Unnamed {
                fields: output_fields,
                syn_repr: syn_repr.clone().into(),
            })
        } else {
            bail!(Error::new(
                ErrorId::ExpectedTupleStructOrVariant,
                &syn_repr,
                format!(
                    "expected tuple struct or tuple variant, found {}",
                    definition.description_for_error()
                ),
                "not a valid pattern",
                context.error_level,
            ));
        }
    }

    pub fn from_struct_pattern(
        syn_repr: syn::PatStruct,
        definition: &StructOrVariantDefinition,
        context: &mut AnalysisContext<'_>,
    ) -> Result<Self> {
        match definition.fields() {
            FieldsDefinitionKind::Named(fields) => {
                let mut seen = HashSet::new();
                let mut output_fields = Vec::new();
                for field in &syn_repr.fields {
                    let field_definition = match &field.member {
                        syn::Member::Named(ident) => fields.get(ident).cloned(),
                        syn::Member::Unnamed(_) => None,
                    };
                    let field_definition = field_definition.ok_or_else(|| {
                        Error::new(
                            ErrorId::NoSuchField,
                            &field.member,
                            format!(
                                "{} has no field `{}`",
                                definition.description_for_error(),
                                member_text(&field.member)
                            ),
                            "no such field",
                            context.error_level,
                        )
                    })?;
                    output_fields.push(PatternField {
                        pattern: Box::new(Pattern::new((*field.pat).clone(), context)?),
                        field_definition,
                        syn_repr: field.clone().into(),
                    });
                    if !seen.insert(&field.member) {
                        bail!(Error::new(
                            ErrorId::DuplicateField,
                            &field.member,
                            format!(
                                "field `{}` bound multiple times in the pattern",
                                member_text(&field.member)
                            ),
                            "multiple uses of the same field",
                            context.error_level,
                        ));
                    }
                }
                Ok(Self::Named {
                    fields: output_fields,
                    syn_repr,
                })
            }
            FieldsDefinitionKind::Unnamed(fields) => {
                let mut seen = HashSet::new();
                let mut output_fields = Vec::new();
                for field in &syn_repr.fields {
                    let field_definition = match &field.member {
                        syn::Member::Named(_) => None,
                        syn::Member::Unnamed(index) => index
                            .index
                            .try_into_type::<usize>()
                            .ok()
                            .and_then(|index| fields.get(index).cloned()),
                    };
                    let field_definition = field_definition.ok_or_else(|| {
                        Error::new(
                            ErrorId::NoSuchField,
                            &field.member,
                            format!(
                                "{} has no field `{}`",
                                definition.description_for_error(),
                                member_text(&field.member)
                            ),
                            "no such field",
                            context.error_level,
                        )
                    })?;
                    output_fields.push(PatternField {
                        pattern: Box::new(Pattern::new((*field.pat).clone(), context)?),
                        field_definition,
                        syn_repr: field.clone().into(),
                    });
                    if !seen.insert(&field.member) {
                        bail!(Error::new(
                            ErrorId::DuplicateField,
                            &field.member,
                            format!(
                                "field `{}` bound multiple times in the pattern",
                                member_text(&field.member)
                            ),
                            "multiple uses of the same field",
                            context.error_level,
                        ));
                    }
                }
                Ok(Self::Unnamed {
                    fields: output_fields,
                    syn_repr: syn_repr.into(),
                })
            }
            FieldsDefinitionKind::Unit => {
                if let Some(field) = syn_repr.fields.first() {
                    bail!(Error::new(
                        ErrorId::NoSuchField,
                        &field.member,
                        format!(
                            "{} has no field `{}`",
                            definition.description_for_error(),
                            member_text(&field.member)
                        ),
                        "no such field",
                        context.error_level,
                    ));
                }
                Ok(Self::Unit)
            }
        }
    }

    pub fn fields_mut(&mut self) -> &mut [PatternField] {
        match self {
            PatternFields::Named { fields, .. } => fields,
            PatternFields::Unnamed { fields, .. } => fields,
            PatternFields::Unit => &mut [],
        }
    }

    pub fn fields(&self) -> &[PatternField] {
        match self {
            PatternFields::Named { fields, .. } => fields,
            PatternFields::Unnamed { fields, .. } => fields,
            PatternFields::Unit => &[],
        }
    }

    /// Pick out the value of every field this pattern names, in pattern order.
    ///
    /// Analysis already paired each sub-pattern with its field definition, so this only
    /// has to look the values up.
    pub fn collect_values(
        &self,
        values: &FieldsValueKind,
        context: &ExecutionContext<'_, '_>,
    ) -> Result<Vec<ValueBox>> {
        self.fields()
            .iter()
            .map(|field| {
                let value = match (values, field.field_definition.ident()) {
                    (FieldsValueKind::Named(values), Some(ident)) => values.get(ident),
                    (FieldsValueKind::Unnamed(values), None) => {
                        values.get(field.field_definition.index())
                    }
                    _ => None,
                };
                value
                    .map(ValueBox::clone_handle)
                    .with_context(context.error_level, || {
                        format!(
                            "missing value for field `{}`",
                            field.field_definition.ident().map_or_else(
                                || field.field_definition.index().to_string(),
                                Ident::to_string
                            )
                        )
                    })
            })
            .collect::<Result<Vec<_>>>()
    }

    pub fn substitute_params(
        &self,
        context: &InterpreterContext,
        span: &Span,
        mapping: &IndexMap<Type, Type>,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        let substitute_fields = |fields: &[PatternField]| {
            fields
                .iter()
                .map(|field| field.substitute_params(context, span, mapping, error_level))
                .collect::<Result<Vec<_>>>()
        };
        Ok(match self {
            PatternFields::Named { fields, syn_repr } => PatternFields::Named {
                fields: substitute_fields(fields)?,
                syn_repr: syn_repr.clone(),
            },
            PatternFields::Unnamed { fields, syn_repr } => PatternFields::Unnamed {
                fields: substitute_fields(fields)?,
                syn_repr: syn_repr.clone(),
            },
            PatternFields::Unit => PatternFields::Unit,
        })
    }
}
