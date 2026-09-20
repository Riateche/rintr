use {
    crate::{
        bail,
        definitions::{
            EnumVariantDiscriminantValue, FieldDefinition, FieldsDefinitionKind,
            StructOrVariantDefinition, SubstitutionContext,
        },
        error::{Error, ErrorId, Result, WithErrSpan},
        execution::{ExecutionContext, MemoryRef, Place, Projection},
        type_::Type,
        type_check::{context::AnalysisContext, member_text, pattern::Pattern},
    },
    cadd::convert::IntoType,
    derive_more::From,
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
    std::sync::Arc,
    std::{borrow::Cow, collections::HashSet},
    syn::spanned::Spanned,
};

#[derive(derive_more::Debug, Clone, From, Serialize, Deserialize)]
pub enum SynPatStructOrVariant {
    Ident(
        #[serde(with = "serde_rc")]
        #[debug(skip)]
        Arc<syn::PatIdent>,
    ),
    Path(
        #[serde(with = "serde_rc")]
        #[debug(skip)]
        Arc<syn::PatPath>,
    ),
    Struct(
        #[serde(with = "serde_rc")]
        #[debug(skip)]
        Arc<syn::PatStruct>,
    ),
    Tuple(
        #[serde(with = "serde_rc")]
        #[debug(skip)]
        Arc<syn::PatTupleStruct>,
    ),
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
        self.definition = self
            .definition
            .substitute_params(context.substitution(context.current_type_substitutions))
            .or_err_span(&self.syn_repr.span())?;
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
        place: &Place,
        value: &MemoryRef,
        context: &mut ExecutionContext<'_, '_>,
    ) -> Result<bool> {
        let fields_value = match &self.definition {
            StructOrVariantDefinition::Struct(_) => value.clone(),
            StructOrVariantDefinition::Variant(definition) => {
                if definition.enum_().has_discriminant_bytes() {
                    let byte_size = definition.discriminant().byte_size();
                    let discriminant_value = EnumVariantDiscriminantValue::load_from_memory(
                        &value.slice(..byte_size)?,
                        definition.enum_().discriminant_type(),
                    )?;
                    if discriminant_value != definition.discriminant() {
                        return Ok(false);
                    }
                    value.slice(byte_size..)?
                } else {
                    // A single-variant enum with no `#[repr]` stores no discriminant, so there is
                    // nothing to check and the fields start at offset 0. This mirrors the layout
                    // `write_aggregate` produces.
                    value.clone()
                }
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
                .byte_size(context.interpreter)
                .or_err_span(&field.syn_repr.span())?;
            let value_slice = fields_value.slice(offset..offset + size)?;
            let field_place = place.clone().project(Projection::Field {
                index: field.field_definition.index(),
                name: field.field_definition.ident().cloned(),
            });
            if !field
                .pattern
                .match_value(&field_place, &value_slice, context)?
            {
                return Ok(false);
            }
        }

        Ok(true)
    }

    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        Ok(Self {
            definition: self.definition.substitute_params(context)?,
            fields: self.fields.substitute_params(context)?,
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
        self.field_definition = self
            .field_definition
            .substitute_params(context.substitution(context.current_type_substitutions))
            .or_err_span(&self.syn_repr.span())?;
        self.pattern.resolve(context)?;
        context.equalize_types(
            &self.pattern.type_,
            &self.pattern.syn_repr.span(),
            self.field_definition.type_(),
            None,
        )
    }

    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        Ok(Self {
            pattern: Box::new(self.pattern.substitute_params(context)?),
            field_definition: self.field_definition.substitute_params(context)?,
            syn_repr: self.syn_repr.clone(),
        })
    }
}

#[derive(derive_more::Debug, Clone, From, Serialize, Deserialize)]
pub enum SynPatOrPatField {
    Pat(
        #[serde(with = "serde_rc")]
        #[debug(skip)]
        Arc<syn::Pat>,
    ),
    PatField(
        #[serde(with = "serde_rc")]
        #[debug(skip)]
        Arc<syn::FieldPat>,
    ),
}

impl SynPatOrPatField {
    pub fn span(&self) -> Cow<'_, Span> {
        match self {
            SynPatOrPatField::Pat(pat) => pat.span(),
            SynPatOrPatField::PatField(pat) => pat.span(),
        }
    }
}

#[derive(derive_more::Debug, Clone, Serialize, Deserialize)]
pub enum PatternFields {
    Named {
        // in syn_repr: rest
        fields: Vec<PatternField>,
        #[serde(with = "serde_rc")]
        #[debug(skip)]
        syn_repr: Arc<syn::PatStruct>,
    },
    Unnamed {
        fields: Vec<PatternField>,
        syn_repr: SynPatTupleOrNamedStruct,
    },
    Unit,
}

#[derive(derive_more::Debug, Clone, From, Serialize, Deserialize)]
pub enum SynPatTupleOrNamedStruct {
    Tuple(
        #[serde(with = "serde_rc")]
        #[debug(skip)]
        Arc<syn::PatTupleStruct>,
    ),
    Named(
        #[serde(with = "serde_rc")]
        #[debug(skip)]
        Arc<syn::PatStruct>,
    ),
}

impl PatternFields {
    pub fn from_tuple_struct_pattern(
        syn_repr: Arc<syn::PatTupleStruct>,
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
                    syn_repr: Arc::new(syn_pattern.clone()).into(),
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
        syn_repr: Arc<syn::PatStruct>,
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
                        syn_repr: Arc::new(field.clone()).into(),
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
                        syn_repr: Arc::new(field.clone()).into(),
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

    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        let substitute_fields = |fields: &[PatternField]| {
            fields
                .iter()
                .map(|field| field.substitute_params(context))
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
